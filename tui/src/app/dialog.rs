//! Modal dialogs: their state and how they react to keys. What a dialog's
//! result *does* is decided by the app (see `actions.rs`).

use crate::keys::{is_printable, plain};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::command_line::CommandLine;
use farm_core::config::MenuEntry;
use farm_core::jobs::{ConflictAnswer, ConflictPolicy, ConflictResolution, ErrorAnswer, JobId};
use std::path::PathBuf;
use std::time::SystemTime;

/// A copy-like operation chosen in a transfer dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferOp {
    /// F5 / Shift+F5.
    Copy,
    /// F6 / Shift+F6.
    Move,
}

/// Conflict policies in the order the transfer dialog cycles through them.
pub const POLICIES: [(ConflictPolicy, &str); 5] = [
    (ConflictPolicy::Ask, "Ask"),
    (ConflictPolicy::Overwrite, "Overwrite"),
    (ConflictPolicy::Skip, "Skip"),
    (ConflictPolicy::OverwriteIfNewer, "Newer"),
    (ConflictPolicy::RenameNew, "Rename"),
];

/// What submitting a [`Form`] does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormKind {
    /// F7 in the editor.
    EditorSearch,
    /// Gray `+`.
    SelectMask,
    /// Gray `-`.
    DeselectMask,
    /// F7.
    MakeDir,
    /// F5/F6 (and Shift variants with `same_panel`).
    Transfer {
        /// Copy or move.
        op: TransferOp,
        /// What to transfer.
        sources: Vec<PathBuf>,
        /// Opened with Shift: the destination is relative to this panel.
        same_panel: bool,
    },
    /// F9 → filter mask.
    Filter,
    /// Alt+F7.
    Find,
    /// F7 in the viewer.
    ViewerSearch,
    /// A form of one of the tools (multi-rename, compare, checksum, ...).
    Tool(super::tools::ToolForm),
    /// Extract (F5 in an archive) or add to archive (Shift+F1).
    Archive(super::archive_forms::ArchiveForm),
    /// Connecting to and changing an SFTP host.
    Sftp(super::sftp_ops::SftpForm),
}

/// One row of a form.
#[derive(Debug, Clone)]
pub enum Control {
    /// Static text.
    Label(String),
    /// A labelled single-line input.
    Text {
        /// Caption shown above the input.
        label: String,
        /// The input.
        line: CommandLine,
    },
    /// A checkbox.
    Check {
        /// Caption.
        label: String,
        /// State.
        checked: bool,
    },
    /// A value cycled through a fixed list.
    Choice {
        /// Caption.
        label: String,
        /// The possible values.
        options: Vec<&'static str>,
        /// Selected value.
        index: usize,
    },
}

impl Control {
    /// A text input prefilled with `text`, cursor at the end.
    pub fn text(label: impl Into<String>, text: &str) -> Control {
        let mut line = CommandLine::new();
        line.set_text(text);
        Control::Text {
            label: label.into(),
            line,
        }
    }

    fn focusable(&self) -> bool {
        !matches!(self, Control::Label(_))
    }
}

/// A dialog of inputs, checkboxes and choices.
#[derive(Debug, Clone)]
pub struct Form {
    /// What submitting does.
    pub kind: FormKind,
    /// Frame title.
    pub title: String,
    /// Rows, top to bottom.
    pub controls: Vec<Control>,
    /// Index of the focused control.
    pub focus: usize,
}

impl Form {
    /// A form focused on its first focusable control.
    pub fn new(kind: FormKind, title: impl Into<String>, controls: Vec<Control>) -> Form {
        let focus = controls.iter().position(Control::focusable).unwrap_or(0);
        Form {
            kind,
            title: title.into(),
            controls,
            focus,
        }
    }

    /// Text of the `n`-th text input.
    pub fn text(&self, n: usize) -> &str {
        self.controls
            .iter()
            .filter_map(|c| match c {
                Control::Text { line, .. } => Some(line.text()),
                _ => None,
            })
            .nth(n)
            .unwrap_or("")
    }

    /// State of the `n`-th checkbox.
    pub fn checked(&self, n: usize) -> bool {
        self.controls
            .iter()
            .filter_map(|c| match c {
                Control::Check { checked, .. } => Some(*checked),
                _ => None,
            })
            .nth(n)
            .unwrap_or(false)
    }

    /// Selected index of the `n`-th choice.
    pub fn choice(&self, n: usize) -> usize {
        self.controls
            .iter()
            .filter_map(|c| match c {
                Control::Choice { index, .. } => Some(*index),
                _ => None,
            })
            .nth(n)
            .unwrap_or(0)
    }

    /// The focused text input, if the focus is on one.
    pub fn focused_line(&mut self) -> Option<&mut CommandLine> {
        match self.controls.get_mut(self.focus) {
            Some(Control::Text { line, .. }) => Some(line),
            _ => None,
        }
    }

    fn move_focus(&mut self, forward: bool) {
        let n = self.controls.len();
        for step in 1..=n {
            let i = if forward {
                (self.focus + step) % n
            } else {
                (self.focus + n - step % n) % n
            };
            if self.controls[i].focusable() {
                self.focus = i;
                return;
            }
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => return Outcome::Submit,
            KeyCode::Tab | KeyCode::Down => self.move_focus(true),
            KeyCode::BackTab | KeyCode::Up => self.move_focus(false),
            _ => match self.controls.get_mut(self.focus) {
                Some(Control::Text { line, .. }) => {
                    edit_line(line, key);
                }
                Some(Control::Check { checked, .. }) => {
                    if matches!(key.code, KeyCode::Char(' ')) {
                        *checked = !*checked;
                    }
                }
                Some(Control::Choice { options, index, .. }) => {
                    let n = options.len().max(1);
                    match key.code {
                        KeyCode::Char(' ') | KeyCode::Right => *index = (*index + 1) % n,
                        KeyCode::Left => *index = (*index + n - 1) % n,
                        _ => {}
                    }
                }
                Some(Control::Label(_)) | None => {}
            },
        }
        Outcome::Pending
    }
}

/// Applies an editing key to a single-line input. Returns whether the key
/// was used.
pub fn edit_line(line: &mut CommandLine, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('w') if key.modifiers == KeyModifiers::CONTROL => line.delete_word_back(),
        KeyCode::Char(c) if is_printable(&key) => line.insert_char(c),
        KeyCode::Backspace => line.backspace(),
        KeyCode::Delete => line.delete_forward(),
        KeyCode::Left => line.move_left(),
        KeyCode::Right => line.move_right(),
        KeyCode::Home => line.home(),
        KeyCode::End => line.end(),
        _ => return false,
    }
    true
}

/// What a confirmation dialog confirms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmKind {
    /// F8.
    Trash(Vec<PathBuf>),
    /// Shift+F8 / Shift+Del.
    Delete(Vec<PathBuf>),
    /// F10.
    Quit,
    /// Esc in the editor with unsaved changes.
    EditorDiscard,
    /// A user-menu command marked `confirm`.
    RunCommand {
        /// The expanded command line.
        cmd: String,
        /// Where to run it.
        cwd: PathBuf,
    },
    /// An SFTP host's key is unknown: trust it?
    TrustHost,
    /// F8 on an SFTP host (always permanent).
    RemoteDelete(Vec<farm_core::vfs::Location>),
}

/// A yes/no question; button 0 confirms, the last button cancels.
#[derive(Debug, Clone)]
pub struct Confirm {
    /// What confirming does.
    pub kind: ConfirmKind,
    /// Frame title.
    pub title: String,
    /// Body lines.
    pub lines: Vec<String>,
    /// Button captions.
    pub buttons: Vec<String>,
    /// Focused button.
    pub focus: usize,
    /// Destructive: drawn as a warning.
    pub danger: bool,
}

/// A destination file exists; how should the job proceed?
#[derive(Debug, Clone)]
pub struct ConflictPrompt {
    /// The asking job.
    pub id: JobId,
    /// Source file.
    pub src: PathBuf,
    /// Existing destination.
    pub dest: PathBuf,
    /// Source size.
    pub src_size: u64,
    /// Source modification time.
    pub src_modified: Option<SystemTime>,
    /// Destination size.
    pub dest_size: u64,
    /// Destination modification time.
    pub dest_modified: Option<SystemTime>,
    /// "Apply to all" checkbox.
    pub apply_all: bool,
    /// Focused button.
    pub focus: usize,
}

/// Buttons of [`ConflictPrompt`], with their hotkeys.
pub const CONFLICT_BUTTONS: [(&str, char, ConflictAnswer); 5] = [
    ("Overwrite", 'o', ConflictAnswer::Overwrite),
    ("Skip", 's', ConflictAnswer::Skip),
    ("Newer", 'n', ConflictAnswer::OverwriteIfNewer),
    ("Rename", 'r', ConflictAnswer::RenameNew),
    ("Cancel job", 'c', ConflictAnswer::Cancel),
];

/// A job step failed; retry, skip or abort?
#[derive(Debug, Clone)]
pub struct ErrorPrompt {
    /// The failing job.
    pub id: JobId,
    /// What failed.
    pub path: PathBuf,
    /// Why.
    pub message: String,
    /// Focused button.
    pub focus: usize,
}

/// Buttons of [`ErrorPrompt`], with their hotkeys.
pub const ERROR_BUTTONS: [(&str, char, ErrorAnswer); 4] = [
    ("Retry", 'r', ErrorAnswer::Retry),
    ("Skip", 's', ErrorAnswer::Skip),
    ("Skip all", 'a', ErrorAnswer::SkipAll),
    ("Abort", 'b', ErrorAnswer::Abort),
];

/// What a menu lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuKind {
    /// Alt+F12: directories, most recent first.
    FolderHistory(Vec<PathBuf>),
    /// Alt+F8: commands, most recent first.
    CommandHistory(Vec<String>),
    /// F9: options of the active panel and the app.
    Options,
    /// F2: the user menu from the config.
    User(Vec<MenuEntry>),
    /// F9 → Commands: the tools.
    Tools,
}

/// A vertical list to pick from.
#[derive(Debug, Clone)]
pub struct Menu {
    /// What the items are.
    pub kind: MenuKind,
    /// Frame title.
    pub title: String,
    /// Item captions with an optional right-aligned hint.
    pub items: Vec<(String, String)>,
    /// Highlighted item.
    pub cursor: usize,
}

/// Information to acknowledge.
#[derive(Debug, Clone)]
pub struct Message {
    /// Frame title.
    pub title: String,
    /// Body lines.
    pub lines: Vec<String>,
    /// Drawn as an error.
    pub error: bool,
}

/// Any modal dialog.
#[derive(Debug, Clone)]
pub enum Dialog {
    /// Inputs.
    Form(Form),
    /// Yes/no.
    Confirm(Confirm),
    /// Job conflict.
    Conflict(ConflictPrompt),
    /// Job error.
    JobError(ErrorPrompt),
    /// List.
    Menu(Menu),
    /// Notice.
    Message(Message),
    /// Password or passphrase.
    Secret(super::secret::SecretPrompt),
}

/// Result of a key in a dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Still open.
    Pending,
    /// Dismissed.
    Cancel,
    /// Form submitted.
    Submit,
    /// Confirm button pressed.
    Button(usize),
    /// Conflict answered.
    Conflict(ConflictResolution),
    /// Error answered.
    JobError(ErrorAnswer),
    /// Menu item chosen.
    Pick(usize),
}

fn cycle(focus: &mut usize, n: usize, code: KeyCode) {
    match code {
        KeyCode::Right | KeyCode::Tab => *focus = (*focus + 1) % n,
        KeyCode::Left | KeyCode::BackTab => *focus = (*focus + n - 1) % n,
        _ => {}
    }
}

fn hotkey(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c) if plain(key) => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

impl Dialog {
    /// Feeds a key to the dialog.
    pub fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        match self {
            Dialog::Form(form) => form.handle_key(key),
            Dialog::Confirm(c) => match key.code {
                KeyCode::Esc => Outcome::Cancel,
                KeyCode::Enter => Outcome::Button(c.focus),
                code => {
                    cycle(&mut c.focus, c.buttons.len().max(1), code);
                    Outcome::Pending
                }
            },
            Dialog::Conflict(p) => {
                let resolve = |answer, apply_to_all| {
                    Outcome::Conflict(ConflictResolution {
                        answer,
                        apply_to_all,
                    })
                };
                match key.code {
                    KeyCode::Esc => resolve(ConflictAnswer::Cancel, false),
                    KeyCode::Enter => resolve(CONFLICT_BUTTONS[p.focus].2, p.apply_all),
                    KeyCode::Char(' ') => {
                        p.apply_all = !p.apply_all;
                        Outcome::Pending
                    }
                    code => match hotkey(&key) {
                        Some('a') => {
                            p.apply_all = !p.apply_all;
                            Outcome::Pending
                        }
                        Some(h) => CONFLICT_BUTTONS
                            .iter()
                            .find(|b| b.1 == h)
                            .map_or(Outcome::Pending, |b| resolve(b.2, p.apply_all)),
                        None => {
                            cycle(&mut p.focus, CONFLICT_BUTTONS.len(), code);
                            Outcome::Pending
                        }
                    },
                }
            }
            Dialog::JobError(p) => match key.code {
                KeyCode::Esc => Outcome::JobError(ErrorAnswer::Abort),
                KeyCode::Enter => Outcome::JobError(ERROR_BUTTONS[p.focus].2),
                code => match hotkey(&key) {
                    Some(h) => ERROR_BUTTONS
                        .iter()
                        .find(|b| b.1 == h)
                        .map_or(Outcome::Pending, |b| Outcome::JobError(b.2)),
                    None => {
                        cycle(&mut p.focus, ERROR_BUTTONS.len(), code);
                        Outcome::Pending
                    }
                },
            },
            Dialog::Menu(m) => {
                let last = m.items.len().saturating_sub(1);
                match key.code {
                    KeyCode::Esc | KeyCode::F(10) => return Outcome::Cancel,
                    KeyCode::Enter if !m.items.is_empty() => return Outcome::Pick(m.cursor),
                    KeyCode::Up => m.cursor = m.cursor.checked_sub(1).unwrap_or(last),
                    KeyCode::Down => m.cursor = if m.cursor >= last { 0 } else { m.cursor + 1 },
                    KeyCode::Home | KeyCode::PageUp => m.cursor = 0,
                    KeyCode::End | KeyCode::PageDown => m.cursor = last,
                    KeyCode::Char(c) if plain(&key) => {
                        if let MenuKind::User(entries) = &m.kind
                            && let Some(i) = entries
                                .iter()
                                .position(|e| e.key == c.to_lowercase().next())
                        {
                            return Outcome::Pick(i);
                        }
                    }
                    _ => {}
                }
                Outcome::Pending
            }
            Dialog::Secret(s) => s.handle_key(key),
            Dialog::Message(_) => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') => Outcome::Cancel,
                _ => Outcome::Pending,
            },
        }
    }

    /// Inserts pasted text into the focused input, if any.
    pub fn paste(&mut self, text: &str) {
        if let Dialog::Secret(s) = self {
            s.paste(text);
        }
        if let Dialog::Form(form) = self
            && let Some(line) = form.focused_line()
        {
            line.insert_str(&single_line(text));
        }
    }

    /// The job this dialog is a prompt of.
    pub fn job(&self) -> Option<JobId> {
        match self {
            Dialog::Conflict(p) => Some(p.id),
            Dialog::JobError(p) => Some(p.id),
            _ => None,
        }
    }
}

/// `text` with line breaks turned into spaces and other control
/// characters removed, for pasting into a one-line input.
pub fn single_line(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\r' | '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}
