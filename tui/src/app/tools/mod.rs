//! Power-user tools that run as an overlay over the panels: multi-rename
//! and editor bulk rename, folder compare and sync, checksums, the
//! attributes dialog, and link creation. Disk work runs on worker threads
//! ([`task::Task`]) polled on every tick.

pub mod attrs;
pub mod checkpoints;
pub mod checksum;
pub mod compare;
mod editor;
mod links;
pub mod rename;
pub mod task;

use super::App;
use super::dialog::{Dialog, Form, Menu, MenuKind};
use crate::event::Effect;
use crate::keymap::Action;
use attrs::AttrsTool;
use checkpoints::{ChangesDialog, CheckpointTool, ScanTool};
use checksum::{ChecksumTool, VerifyTool};
use chrono::{DateTime, Datelike, Local};
use compare::{CompareTool, SyncDialog};
use crossterm::event::{KeyCode, KeyEvent};
use editor::EditorRename;
use farm_core::entry::PanelEntry;
use farm_core::panel::PanelState;
use farm_core::rename::{Date, RenameSource};
use rename::RenameDialog;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::SystemTime;

/// Forms whose submission a tool handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolForm {
    /// The inputs inside the multi-rename dialog (never shown as a dialog).
    RenameFields,
    /// Compare options.
    Compare,
    /// Synchronisation options.
    Sync,
    /// Checksum algorithm.
    Checksum,
    /// File name to save checksum results under.
    SaveChecksums,
    /// Alt+F6: link to `target`.
    Link {
        /// What the link points to.
        target: PathBuf,
    },
}

/// The open tool.
pub enum Tool {
    /// Multi-rename or editor-rename preview.
    Rename(Box<RenameDialog>),
    /// Waiting for the editor to return with edited names.
    EditorRename(EditorRename),
    /// Comparing folders.
    Compare(CompareTool),
    /// Sync preview.
    Sync(SyncDialog),
    /// Computing or showing checksums.
    Checksum(ChecksumTool),
    /// Verifying a checksum file.
    Verify(VerifyTool),
    /// Attributes dialog.
    Attrs(AttrsTool),
    /// Taking a checkpoint.
    Checkpoint(CheckpointTool),
    /// Comparing a checkpoint with its folder.
    Scan(ScanTool),
    /// The changes since a checkpoint.
    Changes(Box<ChangesDialog>),
}

/// Entries of the commands menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    MultiRename,
    EditorRename,
    Compare,
    CompareOptions,
    Sync,
    Checksum,
    Verify,
    Attributes,
    Link,
    Checkpoint,
    Changes,
    Diff,
}

/// Commands menu entries: command, label, and the action whose keys the
/// menu shows as the hint.
const COMMANDS: [(Command, &str, Option<Action>); 12] = [
    (
        Command::MultiRename,
        "Multi-rename",
        Some(Action::MultiRename),
    ),
    (
        Command::EditorRename,
        "Rename in editor",
        Some(Action::EditorRename),
    ),
    (Command::Compare, "Compare folders", Some(Action::Compare)),
    (Command::CompareOptions, "Compare folders…", None),
    (Command::Sync, "Synchronize folders…", None),
    (Command::Checksum, "Checksum…", None),
    (Command::Verify, "Verify checksum file", None),
    (Command::Attributes, "Attributes…", Some(Action::Attributes)),
    (Command::Link, "Create link…", Some(Action::Link)),
    (
        Command::Checkpoint,
        "Checkpoint this folder",
        Some(Action::Checkpoint),
    ),
    (
        Command::Changes,
        "Changes since the checkpoint",
        Some(Action::Changes),
    ),
    (Command::Diff, "Diff the file", Some(Action::Diff)),
];

/// The entries an operation on `panel` acts on: like
/// [`PanelState::targets`], but the entries themselves.
pub(crate) fn target_entries(panel: &PanelState) -> Vec<&PanelEntry> {
    if panel.selected_count() == 0 {
        return panel
            .cursor_entry()
            .filter(|e| !e.is_parent)
            .into_iter()
            .collect();
    }
    panel.entries().filter(|e| panel.is_selected(e)).collect()
}

/// The local calendar date of `time`.
pub(crate) fn local_date(time: SystemTime) -> Date {
    let t = DateTime::<Local>::from(time);
    Date {
        year: t.year(),
        month: u8::try_from(t.month()).unwrap_or(1),
        day: u8::try_from(t.day()).unwrap_or(1),
    }
}

fn rename_source(entry: &PanelEntry) -> RenameSource {
    RenameSource {
        path: entry.path.clone(),
        is_dir: entry.is_dir(),
        date: entry.modified.map(local_date),
    }
}

impl App {
    /// The open tool, if any.
    pub fn tool(&self) -> Option<&Tool> {
        self.tool.as_ref()
    }

    /// Names in panel `i`'s directory, as far as the panel shows them.
    fn panel_names(&self, i: usize) -> HashSet<OsString> {
        self.panels[i]
            .entries()
            .map(|e| e.file_name.clone())
            .collect()
    }

    /// Rename sources for the active panel's targets, with the cursor path.
    fn rename_targets(&self) -> (Vec<RenameSource>, Option<PathBuf>) {
        let panel = self.active_panel();
        let sources = target_entries(panel)
            .into_iter()
            .map(rename_source)
            .collect();
        let cursor = panel
            .cursor_entry()
            .filter(|e| !e.is_parent)
            .map(|e| e.path.clone());
        (sources, cursor)
    }

    /// Keys on the panels that open a tool. Returns whether the key was
    /// used.
    /// Runs a tool bound to a key.
    pub(super) fn tool_action(&mut self, action: Action, fx: &mut Vec<Effect>) {
        let command = match action {
            Action::MultiRename => Command::MultiRename,
            Action::EditorRename => Command::EditorRename,
            Action::Attributes => Command::Attributes,
            Action::Link => Command::Link,
            Action::Compare => Command::Compare,
            _ => return,
        };
        self.run_command(command, fx);
    }

    /// Opens the commands menu (from F9).
    pub(super) fn commands_menu(&mut self) {
        self.dialog = Some(Dialog::Menu(Menu {
            kind: MenuKind::Tools,
            title: "Commands".into(),
            items: COMMANDS
                .iter()
                .map(|(_, label, action)| {
                    let hint = action.map(|a| self.keymap().label(a)).unwrap_or_default();
                    ((*label).to_owned(), hint)
                })
                .collect(),
            cursor: 0,
        }));
    }

    /// Runs entry `index` of the commands menu.
    pub(super) fn pick_command(&mut self, index: usize, fx: &mut Vec<Effect>) {
        if let Some((command, ..)) = COMMANDS.get(index) {
            self.run_command(*command, fx);
        }
    }

    fn run_command(&mut self, command: Command, fx: &mut Vec<Effect>) {
        match command {
            Command::MultiRename => self.open_multi_rename(),
            Command::EditorRename => self.start_editor_rename(fx),
            Command::Compare => self.start_compare(Default::default(), None),
            Command::CompareOptions => self.compare_dialog(),
            Command::Sync => self.sync_dialog(),
            Command::Checksum => self.checksum_dialog(),
            Command::Verify => self.start_verify(),
            Command::Attributes => self.open_attrs(),
            Command::Link => self.link_dialog(),
            Command::Checkpoint => self.start_checkpoint(),
            Command::Changes => self.start_changes(),
            Command::Diff => self.start_diff_cursor(),
        }
    }

    fn open_multi_rename(&mut self) {
        let (sources, cursor) = self.rename_targets();
        if sources.is_empty() {
            return;
        }
        let existing = self.panel_names(self.active);
        self.tool = Some(Tool::Rename(Box::new(RenameDialog::with_rule(
            sources, existing, cursor,
        ))));
    }

    /// Submits a form owned by a tool.
    pub(super) fn submit_tool_form(&mut self, kind: ToolForm, form: &Form) {
        match kind {
            ToolForm::RenameFields => {}
            ToolForm::Compare => self.submit_compare_form(form),
            ToolForm::Sync => self.submit_sync_form(form),
            ToolForm::Checksum => self.submit_checksum_form(form),
            ToolForm::SaveChecksums => self.save_checksums(form.text(0).trim()),
            ToolForm::Link { target } => self.create_link_from(&target, form),
        }
    }

    /// A key while a tool is open.
    pub(super) fn tool_key(&mut self, key: KeyEvent) {
        let Some(mut tool) = self.tool.take() else {
            return;
        };
        let keep = match &mut tool {
            Tool::Rename(d) => self.rename_key(d, key),
            Tool::EditorRename(_) => true,
            Tool::Compare(_) => key.code != KeyCode::Esc,
            Tool::Sync(d) => self.sync_key(d, key),
            Tool::Checksum(t) => self.checksum_key(t, key),
            Tool::Verify(t) => self.verify_key(t, key),
            Tool::Attrs(t) => self.attrs_key(t, key),
            Tool::Checkpoint(_) | Tool::Scan(_) => key.code != KeyCode::Esc,
            Tool::Changes(d) => self.changes_key(d, key),
        };
        // A dropped tool cancels its worker.
        if keep && self.tool.is_none() {
            self.tool = Some(tool);
        }
    }

    /// Pasted text while a tool is open.
    pub(super) fn tool_paste(&mut self, text: &str) {
        match self.tool.as_mut() {
            Some(Tool::Rename(d)) => d.paste(text),
            Some(Tool::Attrs(t)) => t.paste(text),
            _ => {}
        }
    }

    /// Advances workers; called on every tick.
    pub(super) fn poll_tool(&mut self, fx: &mut Vec<Effect>) {
        let Some(mut tool) = self.tool.take() else {
            return;
        };
        let keep = match &mut tool {
            Tool::Rename(d) => self.poll_rename(d, fx),
            Tool::EditorRename(_) => true,
            Tool::Compare(t) => self.poll_compare(t),
            Tool::Sync(_) => true,
            Tool::Checksum(t) => self.poll_checksum(t),
            Tool::Verify(t) => self.poll_verify(t),
            Tool::Attrs(t) => self.poll_attrs(t),
            Tool::Checkpoint(t) => self.poll_checkpoint(t),
            Tool::Scan(t) => self.poll_scan(t),
            Tool::Changes(_) => true,
        };
        if keep && self.tool.is_none() {
            self.tool = Some(tool);
        }
    }
}
