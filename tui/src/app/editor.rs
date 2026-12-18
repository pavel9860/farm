//! The built-in editor (F4): a [`TextBuffer`] on its own screen.

use super::dialog::{Confirm, ConfirmKind, Control, Dialog, Form, FormKind};
use super::{App, Screen};
use crate::keys::{ctrl_char, is_printable};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::textedit::{Encoding, TextBuffer};
use farm_core::textedit_syntax::EditorHighlighter;
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthChar;

/// Tab stops are every this many columns.
pub const TAB: usize = 4;

/// Screen cells taken by `c` when it starts at display column `x`.
pub fn cell_width(c: char, x: usize) -> usize {
    if c == '\t' {
        TAB - x % TAB
    } else if c.is_control() {
        1
    } else {
        c.width().unwrap_or(0)
    }
}

/// Display column of character column `col` in `line`.
pub fn display_col(line: &str, col: usize) -> usize {
    line.chars().take(col).fold(0, |x, c| x + cell_width(c, x))
}

/// State of the editor screen.
pub struct EditorScreen {
    pub(crate) buf: TextBuffer,
    path: PathBuf,
    /// First visible line.
    pub(crate) top: usize,
    /// First visible display column.
    pub(crate) left: usize,
    notice: Option<String>,
    search: String,
    replace: String,
    case_sensitive: bool,
    pub(crate) highlighter: Option<EditorHighlighter>,
}

impl EditorScreen {
    /// The file name shown in the title.
    pub fn title(&self) -> String {
        let name = self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        format!("{name}{}", if self.buf.is_modified() { " [+]" } else { "" })
    }

    /// What the status line says about the file's encoding and grammar.
    pub fn info(&self) -> String {
        let enc = self.buf.encoding().label();
        match &self.highlighter {
            Some(h) => format!("{enc}  {}", h.name()),
            None => enc.to_owned(),
        }
    }

    /// Toggles highlighting (F5).
    fn toggle_syntax(&mut self) {
        if self.highlighter.take().is_none() {
            self.highlighter = self.make_highlighter();
            if self.highlighter.is_none() {
                self.notice = Some("No grammar for this file".into());
            }
        }
    }

    fn make_highlighter(&self) -> Option<EditorHighlighter> {
        let name = self.path.file_name()?.to_string_lossy();
        EditorHighlighter::for_file(&name, self.buf.lines().first().map_or("", String::as_str))
    }

    /// A transient message.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Scrolls so the cursor is inside a `rows` x `cols` window; returns
    /// the cursor's display column.
    pub fn follow_cursor(&mut self, rows: usize, cols: usize) -> usize {
        let (row, col) = self.buf.cursor();
        let x = display_col(&self.buf.lines()[row], col);
        let rows = rows.max(1);
        let cols = cols.max(1);
        if row < self.top {
            self.top = row;
        } else if row >= self.top + rows {
            self.top = row + 1 - rows;
        }
        if x < self.left {
            self.left = x;
        } else if x >= self.left + cols {
            self.left = x + 1 - cols;
        }
        x
    }

    /// Re-reads the file as the next (or previous) encoding. Refused while
    /// there are unsaved changes, which the reload would discard.
    fn reload_as(&mut self, back: bool) {
        if self.buf.is_modified() {
            self.notice = Some("Save or undo your changes before changing the encoding".into());
            return;
        }
        let mut enc = self.buf.encoding();
        for _ in 0..Encoding::ALL.len() {
            enc = enc.cycle(back);
            match TextBuffer::open_as(&self.path, enc) {
                Ok(buf) => {
                    self.buf = buf;
                    self.notice = Some(format!("Reloaded as {}", enc.label()));
                    self.top = 0;
                    self.left = 0;
                    self.highlighter = self
                        .make_highlighter()
                        .filter(|_| self.highlighter.is_some());
                    return;
                }
                Err(_) => continue,
            }
        }
        self.notice = Some("No other encoding fits this file".into());
    }

    fn save(&mut self) {
        self.notice = Some(match self.buf.save(&self.path) {
            Ok(()) => "Saved".into(),
            Err(err) => format!("Save failed: {err}"),
        });
    }

    /// Replaces the selected match, then selects the next one.
    fn replace_step(&mut self) {
        let done = self
            .buf
            .replace_current(&self.search, &self.replace, self.case_sensitive);
        if !done && self.buf.selection().is_none() {
            self.notice = Some(format!("Not found: {}", self.search));
        }
    }

    fn find(&mut self) {
        if !self.buf.find_next(&self.search, self.case_sensitive) {
            self.notice = Some(format!("Not found: {}", self.search));
        }
    }
}

impl App {
    fn editor_rows(&self) -> usize {
        usize::from(self.size.1.saturating_sub(1)).max(1)
    }

    /// Opens `path` in the built-in editor. Files that are not UTF-8 or
    /// look binary open as Latin-1, byte for byte.
    pub(super) fn open_editor(&mut self, path: &Path) {
        match TextBuffer::open(path) {
            Ok(buf) => {
                let mut screen = EditorScreen {
                    buf,
                    path: path.to_path_buf(),
                    top: 0,
                    left: 0,
                    notice: None,
                    search: String::new(),
                    replace: String::new(),
                    case_sensitive: false,
                    highlighter: None,
                };
                if self.settings.config.viewer.syntax {
                    screen.highlighter = screen.make_highlighter();
                }
                if screen.buf.encoding() == Encoding::Latin1 {
                    screen.notice =
                        Some("Not UTF-8: opened as Latin-1 (F8 picks another encoding)".into());
                }
                self.screen = Screen::Editor(Box::new(screen));
            }
            Err(err) => self.error_box(
                "Edit",
                format!("{}: {err} (Shift+F4 uses $EDITOR)", path.display()),
            ),
        }
    }

    pub(super) fn editor_paste(&mut self, text: &str) {
        if let Screen::Editor(e) = &mut self.screen {
            e.buf.insert_str(text);
        }
    }

    pub(super) fn editor_search_from_form(&mut self, form: &Form) {
        if let Screen::Editor(e) = &mut self.screen {
            e.search = form.text(0).to_owned();
            e.replace = form.text(1).to_owned();
            e.case_sensitive = form.checked(0);
            if form.checked(1) {
                let n = e.buf.replace_all(&e.search, &e.replace, e.case_sensitive);
                e.notice = Some(format!("Replaced {n}"));
            } else if !e.replace.is_empty() {
                e.replace_step();
            } else {
                e.find();
            }
        }
    }

    /// Leaves the editor, discarding unsaved changes.
    pub(super) fn close_editor(&mut self) {
        self.screen = Screen::Panels;
    }

    pub(super) fn editor_key(&mut self, key: KeyEvent) {
        let rows = self.editor_rows();
        let Screen::Editor(e) = &mut self.screen else {
            return;
        };
        e.notice = None;
        let mods = key.modifiers;
        let none = mods.is_empty();
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::F(10) if none => {
                if e.buf.is_modified() {
                    self.dialog = Some(Dialog::Confirm(Confirm {
                        kind: ConfirmKind::EditorDiscard,
                        title: "Unsaved changes".into(),
                        lines: vec![
                            "Discard the changes?".into(),
                            "Cancel, then F2 saves.".into(),
                        ],
                        buttons: vec!["Discard".into(), "Cancel".into()],
                        focus: 1,
                        danger: true,
                    }));
                } else {
                    self.screen = Screen::Panels;
                }
            }
            KeyCode::F(2) if none => e.save(),
            KeyCode::Char(_) if ctrl_char(&key, 's') => e.save(),
            KeyCode::Char(_) if ctrl_char(&key, 'z') => {
                if !e.buf.undo() {
                    e.notice = Some("Nothing to undo".into());
                }
            }
            KeyCode::Char(_) if ctrl_char(&key, 'r') => {
                if !e.buf.redo() {
                    e.notice = Some("Nothing to redo".into());
                }
            }
            KeyCode::Char(_) if ctrl_char(&key, 'y') => e.buf.delete_line(),
            KeyCode::Char(_) if ctrl_char(&key, 'a') => e.buf.select_all(),
            KeyCode::Char(_) if ctrl_char(&key, 'c') => copy(e, &mut self.clipboard),
            KeyCode::Insert if ctrl => copy(e, &mut self.clipboard),
            KeyCode::Char(_) if ctrl_char(&key, 'x') => cut(e, &mut self.clipboard),
            KeyCode::Delete if mods == KeyModifiers::SHIFT => cut(e, &mut self.clipboard),
            KeyCode::Char(_) if ctrl_char(&key, 'v') => e.buf.insert_str(&self.clipboard),
            KeyCode::Insert if mods == KeyModifiers::SHIFT => e.buf.insert_str(&self.clipboard),
            KeyCode::F(5) if none => e.toggle_syntax(),
            KeyCode::F(8) if none => e.reload_as(false),
            KeyCode::F(8) if mods == KeyModifiers::SHIFT => e.reload_as(true),
            KeyCode::Char(_) if ctrl_char(&key, 't') => {
                let n = e.buf.trim_trailing_whitespace();
                e.notice = Some(format!("Trimmed {n} line(s)"));
            }
            KeyCode::F(7) if none => {
                let form = Form::new(
                    FormKind::EditorSearch,
                    "Find / replace",
                    vec![
                        Control::text("Search for:", &e.search),
                        Control::text("Replace with (empty: just find):", &e.replace),
                        Control::Check {
                            label: "Case sensitive".into(),
                            checked: e.case_sensitive,
                        },
                        Control::Check {
                            label: "Replace all".into(),
                            checked: false,
                        },
                    ],
                );
                self.dialog = Some(Dialog::Form(form));
            }
            KeyCode::F(7) if mods == KeyModifiers::SHIFT => e.find(),
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End => {
                e.buf.set_selecting(mods.contains(KeyModifiers::SHIFT));
                match key.code {
                    KeyCode::Up => e.buf.move_rows(-1),
                    KeyCode::Down => e.buf.move_rows(1),
                    KeyCode::PageUp => e.buf.move_rows(-(rows as isize - 1).max(1)),
                    KeyCode::PageDown => e.buf.move_rows((rows as isize - 1).max(1)),
                    KeyCode::Left => e.buf.left(),
                    KeyCode::Right => e.buf.right(),
                    KeyCode::Home if ctrl => e.buf.top(),
                    KeyCode::End if ctrl => e.buf.bottom(),
                    KeyCode::Home => e.buf.home(),
                    _ => e.buf.end(),
                }
            }
            KeyCode::Enter => e.buf.insert_newline(),
            KeyCode::Backspace => e.buf.backspace(),
            KeyCode::Delete => e.buf.delete(),
            KeyCode::Tab if none => {
                let tab = if e.buf.uses_tabs() {
                    "\t".to_owned()
                } else {
                    " ".repeat(TAB)
                };
                e.buf.insert_str(&tab);
            }
            KeyCode::Char(c) if is_printable(&key) => e.buf.insert_char(c),
            _ => {}
        }
    }
}

/// One screen cell of a line: the text drawn in it and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Column in the window (0 is the left edge).
    pub x: usize,
    /// What is drawn (a base character plus any combining marks).
    pub text: String,
    /// Byte offset of the source character in the line.
    pub byte: usize,
    /// Character column of the source character.
    pub col: usize,
}

/// The cells of `line` between display columns `left` and `left + cols`.
/// Tabs become spaces, control characters `·`, and a wide character cut by
/// either edge blanks.
pub fn cells(line: &str, left: usize, cols: usize) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    let mut x = 0;
    for (col, (byte, c)) in line.char_indices().enumerate() {
        let w = cell_width(c, x);
        let end = x + w;
        if x >= left + cols {
            break;
        }
        if w == 0 {
            if let Some(last) = out.last_mut().filter(|_| x > left || left == 0) {
                last.text.push(c);
            }
            continue;
        }
        let whole = x >= left && end <= left + cols;
        for cell_x in x.max(left)..end.min(left + cols) {
            let text = if !whole || c == '\t' {
                ' '
            } else if c.is_control() {
                '·'
            } else {
                c
            };
            // A wide character's second cell stays empty so the terminal
            // does not draw it twice.
            let text = if whole && cell_x > x && c != '\t' {
                String::new()
            } else {
                text.to_string()
            };
            out.push(Cell {
                x: cell_x - left,
                text,
                byte,
                col,
            });
        }
        x = end;
    }
    out
}

/// `line` as it appears between display columns `left` and `left + cols`.
pub fn visible_text(line: &str, left: usize, cols: usize) -> String {
    cells(line, left, cols)
        .into_iter()
        .map(|c| c.text)
        .collect()
}

fn copy(e: &mut EditorScreen, clipboard: &mut String) {
    match e.buf.selected_text() {
        Some(text) => *clipboard = text,
        None => e.notice = Some("Nothing selected".into()),
    }
}

fn cut(e: &mut EditorScreen, clipboard: &mut String) {
    match e.buf.cut() {
        Some(text) => *clipboard = text,
        None => e.notice = Some("Nothing selected".into()),
    }
}
