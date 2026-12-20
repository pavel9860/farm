//! Keys on the panels screen: navigation, selection, the command line,
//! quick search and the function keys.

use super::App;
use super::dialog::{Control, Dialog, Form, FormKind};
use crate::event::Effect;
use crate::keymap::EmptyLine;
use crate::keys::{ctrl_char, is_printable};
use crate::shell::quote;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::associate::Association;
use farm_core::dispatch::{Command, parse_command};
use farm_core::panel::{EnterResult, PanelState};
use std::path::{MAIN_SEPARATOR, Path};

impl App {
    /// A key on the panels screen. Order: the open quick-search box; the
    /// command line's editing keys while it holds text; bare keys of an
    /// empty command line; the keymap's chords; then Alt+character
    /// (quick search) and typing. A pending `g` (vim) followed by another
    /// character is typed together with it.
    pub(super) fn panel_key(&mut self, key: KeyEvent, fx: &mut Vec<Effect>) {
        let pending = self.settings.keymap.take_pending();
        if self.quick_search.is_some() && self.quick_search_key(key) {
            return;
        }
        if let (Some(first), KeyCode::Char(c)) = (pending, key.code)
            && c != first
            && is_printable(&key)
            && self.command.is_empty()
        {
            self.history.reset_navigation();
            self.command.insert_char(first);
        }
        let cmd_empty = self.command.is_empty();
        if !cmd_empty && self.command_edit_key(key, fx) {
            return;
        }
        if let KeyCode::Char(c) = key.code
            && cmd_empty
            && is_printable(&key)
        {
            match self.settings.keymap.empty_line(c, pending) {
                EmptyLine::Action(action) => return self.run_action(action, fx),
                EmptyLine::Pending => return,
                EmptyLine::Type => {}
            }
        }
        if let Some(action) = self.settings.keymap.resolve(&key) {
            self.run_action(action, fx);
            return;
        }
        let none = key.modifiers.is_empty();
        match key.code {
            KeyCode::Char(c)
                if key.modifiers - KeyModifiers::SHIFT == KeyModifiers::ALT && !c.is_control() =>
            {
                self.quick_search = Some(String::new());
                self.quick_search_type(c);
            }
            KeyCode::Char(c) if is_printable(&key) => {
                self.history.reset_navigation();
                self.command.insert_char(c);
            }
            KeyCode::Backspace if none || key.modifiers == KeyModifiers::SHIFT => {
                self.command.backspace();
            }
            KeyCode::Delete if none => self.command.delete_forward(),
            _ => {}
        }
    }

    /// Keys that edit or submit a command line holding text, whatever the
    /// keymap binds them to. Returns whether the key was used.
    fn command_edit_key(&mut self, key: KeyEvent, fx: &mut Vec<Effect>) -> bool {
        let none = key.modifiers.is_empty();
        match key.code {
            KeyCode::Enter if none => self.run_command_line(fx),
            KeyCode::Backspace if none || key.modifiers == KeyModifiers::SHIFT => {
                self.command.backspace();
            }
            KeyCode::Delete if none => self.command.delete_forward(),
            KeyCode::Home | KeyCode::End | KeyCode::Left | KeyCode::Right => {
                super::dialog::edit_line(&mut self.command, key);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn mask_dialog(&mut self, kind: FormKind) {
        let title = if kind == FormKind::SelectMask {
            "Select"
        } else {
            "Deselect"
        };
        self.dialog = Some(Dialog::Form(Form::new(
            kind,
            title,
            vec![Control::text("Mask:", "*")],
        )));
    }

    pub(super) fn go_parent(&mut self, i: usize) {
        let up = self.panels[i].cwd().parent().map(Path::to_path_buf);
        if let Some(up) = up
            && self.panels[i].plan_local_change(&up).is_some()
        {
            self.change_dir(i, &up);
            return;
        }
        match self.panels[i].go_parent() {
            Ok(()) => self.after_dir_change(i),
            Err(err) if self.sftp_retry(i, std::path::Path::new(".."), &err) => {}
            Err(err) => self.error_box("Change directory", err.to_string()),
        }
    }

    /// Enter on the cursor row: enter directories, open files according to
    /// their association.
    pub(super) fn open_cursor(&mut self, fx: &mut Vec<Effect>) {
        if self.archive_open(false) {
            return;
        }
        let a = self.active;
        let dir = self.panels[a]
            .cursor_entry()
            .filter(|e| e.is_dir() || e.is_parent)
            .map(|e| (e.is_parent, e.file_name.clone()));
        match dir {
            Some((true, _)) => return self.go_parent(a),
            Some((false, name)) if self.panels[a].plan_local_change(Path::new(&name)).is_some() => {
                self.change_dir(a, Path::new(&name));
                return;
            }
            _ => {}
        }
        match self.panels[a].enter_cursor() {
            Ok(EnterResult::ChangedDir) => self.after_dir_change(a),
            Ok(EnterResult::OpenFile(path)) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                match self.associations.resolve(name) {
                    Association::InternalViewer => self.open_viewer(path),
                    Association::SystemDefault => fx.push(Effect::OpenSystem { path }),
                    Association::ExternalCommand(template) => {
                        match self.expand_command(template, Some(&path)) {
                            Ok(cmd) => fx.push(Effect::RunShell {
                                cmd,
                                cwd: self.panels[a].host_dir().to_path_buf(),
                            }),
                            Err(err) => self.error_box("Open", err.to_string()),
                        }
                    }
                }
            }
            Ok(EnterResult::Nothing) => {}
            Err(err) => {
                let target = self.panels[a].cursor_entry().map(|e| e.path.clone());
                if !target.is_some_and(|t| self.sftp_retry(a, &t, &err)) {
                    self.error_box("Open", err.to_string());
                }
            }
        }
    }

    pub(super) fn view_cursor(&mut self, fx: &mut Vec<Effect>) {
        if self.archive_view() {
            return;
        }
        let Some(entry) = self.active_panel().cursor_entry() else {
            return;
        };
        if entry.is_parent {
            return;
        }
        if entry.is_dir() {
            self.compute_dir_sizes();
        } else {
            let path = entry.path.clone();
            if self.image_wants_desktop_viewer(&path) {
                fx.push(Effect::OpenSystem { path });
            } else {
                self.open_viewer(path);
            }
        }
    }

    pub(super) fn edit_cursor(&mut self, fx: &mut Vec<Effect>, builtin: bool) {
        let panel = self.active_panel();
        if let Some(entry) = panel.cursor_entry().filter(|e| !e.is_parent && !e.is_dir()) {
            if builtin {
                let path = entry.path.clone();
                self.open_editor(&path);
                return;
            }
            let panel = self.active_panel();
            let Some(entry) = panel.cursor_entry() else {
                return;
            };
            fx.push(Effect::Edit {
                path: entry.path.clone(),
                cwd: panel.host_dir().to_path_buf(),
            });
        }
    }

    fn run_command_line(&mut self, fx: &mut Vec<Effect>) {
        let line = self.command.submit();
        self.history.push(&line);
        if self.sftp_command(&line) || self.run_z_command(&line) {
            return;
        }
        let a = self.active;
        let cwd = self.panels[a].cwd().to_path_buf();
        match parse_command(&line, &cwd, self.home.as_deref()) {
            Command::Empty => {}
            Command::ChangeDir(path) => {
                self.change_dir(a, &path);
            }
            Command::ChangeDirBack => match self.panels[a].change_dir_back() {
                Ok(()) => self.after_dir_change(a),
                Err(err) => self.error_box("Change directory", err.to_string()),
            },
            Command::Shell(cmd) => {
                let cwd = self.panels[a].host_dir().to_path_buf();
                fx.push(Effect::RunShell { cmd, cwd });
            }
        }
    }

    pub(super) fn history_older(&mut self) {
        let current = self.command.text().to_owned();
        if let Some(line) = self.history.older(&current).map(str::to_owned) {
            self.command.set_text(&line);
        }
    }

    pub(super) fn history_newer(&mut self) {
        if let Some(line) = self.history.newer().map(str::to_owned) {
            self.command.set_text(&line);
        }
    }

    pub(super) fn insert_cursor_name(&mut self) {
        if let Some(entry) = self.active_panel().cursor_entry() {
            let text = format!("{} ", quote(&entry.name));
            self.command.insert_str(&text);
        }
    }

    pub(super) fn insert_panel_path(&mut self, i: usize) {
        let mut path = if self.panels[i].is_remote() {
            self.panels[i].display_dir()
        } else {
            self.panels[i].cwd().display().to_string()
        };
        if !path.ends_with(MAIN_SEPARATOR) {
            path.push(MAIN_SEPARATOR);
        }
        self.command.insert_str(&quote(&path));
    }

    /// Handles a key while the quick-search box is open. Returns false if
    /// the key closed the box and should be processed normally.
    fn quick_search_key(&mut self, key: KeyEvent) -> bool {
        let a = self.active;
        let Some(text) = self.quick_search.clone() else {
            return false;
        };
        let alt_typed = key.modifiers - KeyModifiers::SHIFT == KeyModifiers::ALT;
        match key.code {
            KeyCode::Esc => self.quick_search = None,
            KeyCode::Enter if key.modifiers.is_empty() => self.quick_search = None,
            KeyCode::Enter if key.modifiers == KeyModifiers::CONTROL => {
                self.panels[a].quick_search(&text, true);
            }
            _ if ctrl_char(&key, 'j') => {
                self.panels[a].quick_search(&text, true);
            }
            KeyCode::Down if key.modifiers.is_empty() => {
                self.panels[a].quick_search(&text, true);
            }
            KeyCode::Up if key.modifiers.is_empty() => {
                quick_search_back(&mut self.panels[a], &text);
            }
            KeyCode::Backspace => {
                let mut shorter = text;
                shorter.pop();
                if !shorter.is_empty() {
                    self.panels[a].quick_search(&shorter, false);
                }
                self.quick_search = Some(shorter);
            }
            KeyCode::Char(c) if is_printable(&key) || (alt_typed && !c.is_control()) => {
                self.quick_search_type(c);
            }
            _ => {
                self.quick_search = None;
                return false;
            }
        }
        true
    }

    /// Adds `c` to the quick-search text if some entry still matches.
    fn quick_search_type(&mut self, c: char) {
        let Some(text) = self.quick_search.as_mut() else {
            return;
        };
        let mut candidate = text.clone();
        candidate.push(c);
        if self.panels[self.active].quick_search(&candidate, false) {
            *text = candidate;
        }
    }
}

/// Moves the cursor to the previous entry whose name starts with `prefix`
/// (case-insensitive), wrapping around; the counterpart of
/// [`PanelState::quick_search`] with `from_next`.
fn quick_search_back(panel: &mut PanelState, prefix: &str) -> bool {
    let needle: Vec<char> = prefix.chars().flat_map(char::to_lowercase).collect();
    let len = panel.len();
    let cursor = panel.cursor();
    for step in 1..=len {
        let pos = (cursor + len - step % len) % len;
        let Some(entry) = panel.entry(pos) else {
            continue;
        };
        let mut name = entry.name.chars().flat_map(char::to_lowercase);
        if !entry.is_parent && needle.iter().all(|&c| name.next() == Some(c)) {
            panel.set_cursor(pos);
            return true;
        }
    }
    false
}
