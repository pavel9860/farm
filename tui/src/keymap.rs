//! The panels-screen keymap: built-in Far bindings (plus the vim layer
//! when `ui.keymap = "vim"`) with the config's `[keys]` laid over them.
//!
//! Lookup has three parts. Chords ([`Keymap::resolve`]) are the global
//! shortcuts. Bare printable keys never are: they type into the command
//! line, except on an empty command line, where [`Keymap::empty_line`]
//! gives gray `+` `-` `*` (and the vim keys) their action.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::config::{Key, KeyBinding, KeyChord, KeymapPreset, default_bindings};

/// Something a key can do on the panels screen; one per name in
/// [`farm_core::config::ACTIONS`] except `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Action {
    Help,
    UserMenu,
    View,
    Edit,
    EditExternal,
    Copy,
    CopyHere,
    Move,
    Rename,
    Mkdir,
    Find,
    Trash,
    Delete,
    Options,
    Quit,
    Jobs,
    CommandHistory,
    FolderHistory,
    EditConfig,
    Commands,
    Refresh,
    SwitchPanel,
    SwapPanels,
    ToggleInactive,
    Fullscreen,
    QuickView,
    UserScreen,
    ToggleHidden,
    ViewBrief,
    ViewFull,
    ViewWide,
    ViewDetailed,
    SortName,
    SortExtension,
    SortModified,
    SortSize,
    Unsorted,
    CursorUp,
    CursorDown,
    CursorLeft,
    CursorRight,
    PageUp,
    PageDown,
    CursorHome,
    CursorEnd,
    Open,
    EnterDir,
    GoParent,
    GoRoot,
    QuickSearch,
    Select,
    SelectUp,
    SelectMask,
    DeselectMask,
    InvertSelection,
    Cancel,
    InsertName,
    InsertLeftPath,
    InsertRightPath,
    HistoryPrev,
    HistoryNext,
    DeleteWord,
    Bookmarks,
    Jump,
    Tree,
    Undo,
    MultiRename,
    EditorRename,
    Attributes,
    Link,
    Compare,
    ArchiveAdd,
    /// Connect to an SFTP host.
    Connect,
    /// Give the current folder bookmark digit N.
    SetBookmark(u8),
    /// Drive (mount point) menu for the left panel.
    DriveLeft,
    /// Drive (mount point) menu for the right panel.
    DriveRight,
}

/// Action names and the actions they stand for.
const NAMES: &[(&str, Action)] = &[
    ("help", Action::Help),
    ("user_menu", Action::UserMenu),
    ("view", Action::View),
    ("edit", Action::Edit),
    ("edit_external", Action::EditExternal),
    ("copy", Action::Copy),
    ("copy_here", Action::CopyHere),
    ("move", Action::Move),
    ("rename", Action::Rename),
    ("mkdir", Action::Mkdir),
    ("find", Action::Find),
    ("trash", Action::Trash),
    ("delete", Action::Delete),
    ("options", Action::Options),
    ("quit", Action::Quit),
    ("jobs", Action::Jobs),
    ("command_history", Action::CommandHistory),
    ("folder_history", Action::FolderHistory),
    ("edit_config", Action::EditConfig),
    ("commands", Action::Commands),
    ("refresh", Action::Refresh),
    ("switch_panel", Action::SwitchPanel),
    ("swap_panels", Action::SwapPanels),
    ("toggle_inactive", Action::ToggleInactive),
    ("fullscreen", Action::Fullscreen),
    ("quick_view", Action::QuickView),
    ("user_screen", Action::UserScreen),
    ("toggle_hidden", Action::ToggleHidden),
    ("view_brief", Action::ViewBrief),
    ("view_full", Action::ViewFull),
    ("view_wide", Action::ViewWide),
    ("view_detailed", Action::ViewDetailed),
    ("sort_name", Action::SortName),
    ("sort_extension", Action::SortExtension),
    ("sort_modified", Action::SortModified),
    ("sort_size", Action::SortSize),
    ("unsorted", Action::Unsorted),
    ("cursor_up", Action::CursorUp),
    ("cursor_down", Action::CursorDown),
    ("cursor_left", Action::CursorLeft),
    ("cursor_right", Action::CursorRight),
    ("page_up", Action::PageUp),
    ("page_down", Action::PageDown),
    ("cursor_home", Action::CursorHome),
    ("cursor_end", Action::CursorEnd),
    ("open", Action::Open),
    ("enter_dir", Action::EnterDir),
    ("go_parent", Action::GoParent),
    ("go_root", Action::GoRoot),
    ("quick_search", Action::QuickSearch),
    ("select", Action::Select),
    ("select_up", Action::SelectUp),
    ("select_mask", Action::SelectMask),
    ("deselect_mask", Action::DeselectMask),
    ("invert_selection", Action::InvertSelection),
    ("cancel", Action::Cancel),
    ("insert_name", Action::InsertName),
    ("insert_left_path", Action::InsertLeftPath),
    ("insert_right_path", Action::InsertRightPath),
    ("history_prev", Action::HistoryPrev),
    ("history_next", Action::HistoryNext),
    ("delete_word", Action::DeleteWord),
    ("bookmarks", Action::Bookmarks),
    ("jump", Action::Jump),
    ("tree", Action::Tree),
    ("undo", Action::Undo),
    ("multi_rename", Action::MultiRename),
    ("editor_rename", Action::EditorRename),
    ("attributes", Action::Attributes),
    ("link", Action::Link),
    ("compare", Action::Compare),
    ("archive_add", Action::ArchiveAdd),
    ("connect", Action::Connect),
    ("set_bookmark_0", Action::SetBookmark(0)),
    ("set_bookmark_1", Action::SetBookmark(1)),
    ("set_bookmark_2", Action::SetBookmark(2)),
    ("set_bookmark_3", Action::SetBookmark(3)),
    ("set_bookmark_4", Action::SetBookmark(4)),
    ("set_bookmark_5", Action::SetBookmark(5)),
    ("set_bookmark_6", Action::SetBookmark(6)),
    ("set_bookmark_7", Action::SetBookmark(7)),
    ("set_bookmark_8", Action::SetBookmark(8)),
    ("set_bookmark_9", Action::SetBookmark(9)),
    ("drive_left", Action::DriveLeft),
    ("drive_right", Action::DriveRight),
];

impl Action {
    /// The action called `name` in the config (`none` is no action).
    pub fn from_name(name: &str) -> Option<Action> {
        NAMES.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    /// A label of at most six characters for the function-key bar.
    pub fn short_label(self) -> &'static str {
        match self {
            Action::Help => "Help",
            Action::UserMenu => "Menu",
            Action::View => "View",
            Action::Edit => "Edit",
            Action::EditExternal => "EditExt",
            Action::Copy | Action::CopyHere => "Copy",
            Action::Move | Action::Rename => "RenMov",
            Action::Mkdir => "MkFold",
            Action::Trash | Action::Delete => "Delete",
            Action::Options => "Option",
            Action::Quit => "Quit",
            Action::Jobs => "Jobs",
            Action::Find => "Find",
            Action::Refresh => "Reread",
            Action::Tree => "Tree",
            Action::Undo => "Undo",
            Action::Bookmarks => "Bookmk",
            Action::Jump => "Jump",
            Action::Compare => "Compar",
            Action::ArchiveAdd => "Pack",
            Action::Connect => "SFTP",
            Action::DriveLeft => "Left",
            Action::DriveRight => "Right",
            Action::MultiRename | Action::EditorRename => "Rename",
            Action::Attributes => "Attrs",
            Action::Link => "Link",
            Action::QuickView => "QView",
            Action::EditConfig => "Config",
            Action::Commands => "Cmds",
            Action::CommandHistory | Action::FolderHistory => "Histry",
            _ => "",
        }
    }

    /// The action's config name.
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(_, a)| *a == self)
            .map_or("none", |(n, _)| n)
    }
}

/// Bare keys of the empty command line in every keymap: gray `+`, `-`, `*`.
const EMPTY_LINE_FAR: &[(char, Action)] = &[
    ('+', Action::SelectMask),
    ('-', Action::DeselectMask),
    ('*', Action::InvertSelection),
];

/// Bare keys the vim preset adds on an empty command line; `g` starts the
/// two-key `gg`.
pub const EMPTY_LINE_VIM: &[(char, Action)] = &[
    ('j', Action::CursorDown),
    ('k', Action::CursorUp),
    ('h', Action::GoParent),
    ('l', Action::Open),
    ('G', Action::CursorEnd),
    ('/', Action::QuickSearch),
];

/// What a bare printable key does on an empty command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyLine {
    /// Run the action.
    Action(Action),
    /// The first key of a sequence; wait for the next.
    Pending,
    /// Type the character into the command line.
    Type,
}

/// The panels-screen keymap in effect.
#[derive(Debug, Clone)]
pub struct Keymap {
    /// Chord bindings in listing order: built-in first, then the config's.
    bindings: Vec<(KeyChord, Action)>,
    preset: KeymapPreset,
    /// First key of a pending vim sequence (`g`).
    pending: Option<char>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::new(KeymapPreset::Far, &[])
    }
}

impl Keymap {
    /// The built-in keymap for `preset` with `user` bindings laid over it:
    /// a user chord replaces whatever the chord did; `none` unbinds it.
    /// Later entries win over earlier ones for the same chord.
    pub fn new(preset: KeymapPreset, user: &[KeyBinding]) -> Keymap {
        let mut bindings: Vec<(KeyChord, Action)> = default_bindings()
            .into_iter()
            .filter_map(|(c, name)| Action::from_name(name).map(|a| (c, a)))
            .collect();
        for b in user {
            bindings.retain(|(c, _)| *c != b.chord);
            if let Some(action) = Action::from_name(b.action) {
                bindings.push((b.chord, action));
            }
        }
        Keymap {
            bindings,
            preset,
            pending: None,
        }
    }

    /// The preset the keymap was built from.
    pub fn preset(&self) -> KeymapPreset {
        self.preset
    }

    /// The action bound to exactly `chord`.
    pub fn lookup(&self, chord: &KeyChord) -> Option<Action> {
        self.bindings
            .iter()
            .find(|(c, _)| c == chord)
            .map(|(_, a)| *a)
    }

    /// The action for a key event. A character chord with Shift that has
    /// no binding of its own falls back to the chord without Shift.
    pub fn resolve(&self, key: &KeyEvent) -> Option<Action> {
        let chord = chord_of(key)?;
        self.lookup(&chord).or_else(|| {
            (chord.shift && matches!(chord.key, Key::Char(_))).then_some(())?;
            self.lookup(&KeyChord {
                shift: false,
                ..chord
            })
        })
    }

    /// The chords bound to `action`, in listing order.
    pub fn chords(&self, action: Action) -> Vec<KeyChord> {
        self.bindings
            .iter()
            .filter(|(_, a)| *a == action)
            .map(|(c, _)| *c)
            .collect()
    }

    /// The chords of `action` for display ("Ctrl+R  F5"); empty when
    /// unbound.
    pub fn label(&self, action: Action) -> String {
        self.chords(action)
            .iter()
            .map(pretty)
            .collect::<Vec<_>>()
            .join("  ")
    }

    /// Function-key bar labels: the action of F1..F12 without modifiers.
    pub fn fkey_labels(&self) -> [&'static str; 12] {
        let mut labels = [""; 12];
        for (n, label) in (1u8..).zip(labels.iter_mut()) {
            let chord = KeyChord {
                key: Key::F(n),
                ctrl: false,
                alt: false,
                shift: false,
            };
            *label = self.lookup(&chord).map_or("", Action::short_label);
        }
        labels
    }

    /// Takes the first key of a pending sequence, clearing it.
    pub fn take_pending(&mut self) -> Option<char> {
        self.pending.take()
    }

    /// What bare character `c` does on an empty command line, given the
    /// key before it if that started a sequence.
    pub fn empty_line(&mut self, c: char, pending: Option<char>) -> EmptyLine {
        if let Some((_, a)) = EMPTY_LINE_FAR.iter().find(|(k, _)| *k == c) {
            return EmptyLine::Action(*a);
        }
        if self.preset != KeymapPreset::Vim {
            return EmptyLine::Type;
        }
        if c == 'g' {
            if pending == Some('g') {
                return EmptyLine::Action(Action::CursorHome);
            }
            self.pending = Some('g');
            return EmptyLine::Pending;
        }
        EMPTY_LINE_VIM
            .iter()
            .find(|(k, _)| *k == c)
            .map_or(EmptyLine::Type, |(_, a)| EmptyLine::Action(*a))
    }
}

/// The chord of a key event; letters are lower case with Shift set for
/// upper case. Keys a chord cannot name give `None`.
pub fn chord_of(key: &KeyEvent) -> Option<KeyChord> {
    let mods = key.modifiers;
    let mut shift = mods.contains(KeyModifiers::SHIFT);
    let key = match key.code {
        KeyCode::Char(c) => {
            if c.is_uppercase() {
                shift = true;
            }
            Key::Char(c.to_lowercase().next().unwrap_or(c))
        }
        KeyCode::F(n) => Key::F(n),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => {
            shift = true;
            Key::Tab
        }
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Insert => Key::Insert,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        _ => return None,
    };
    Some(KeyChord {
        key,
        ctrl: mods.contains(KeyModifiers::CONTROL),
        alt: mods.contains(KeyModifiers::ALT),
        shift,
    })
}

/// A chord as the help screen shows it: `Ctrl+Shift+M`, `Alt+F7`, `PgUp`.
pub fn pretty(chord: &KeyChord) -> String {
    let mut out = String::new();
    for (on, name) in [
        (chord.ctrl, "Ctrl+"),
        (chord.alt, "Alt+"),
        (chord.shift, "Shift+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    match chord.key {
        Key::Char(' ') => out.push_str("Space"),
        Key::Char(c) => out.extend(c.to_uppercase()),
        Key::F(n) => out.push_str(&format!("F{n}")),
        other => out.push_str(match other {
            Key::Enter => "Enter",
            Key::Esc => "Esc",
            Key::Tab => "Tab",
            Key::Backspace => "Backspace",
            Key::Delete => "Del",
            Key::Insert => "Ins",
            Key::Home => "Home",
            Key::End => "End",
            Key::PageUp => "PgUp",
            Key::PageDown => "PgDn",
            Key::Up => "Up",
            Key::Down => "Down",
            Key::Left => "Left",
            Key::Right => "Right",
            Key::Char(_) | Key::F(_) => "",
        }),
    }
    out
}

#[cfg(test)]
mod tests;
