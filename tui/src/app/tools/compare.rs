//! Folder compare (selects what is missing or newer on each side, like
//! Far) and the synchronisation preview built on it.

use super::task::{Polled, Task};
use super::{Tool, ToolForm};
use crate::app::App;
use crate::app::dialog::{Control, Dialog, Form, FormKind};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::compare::sync::{SyncDirection, SyncItem, plan_sync, sync_jobs};
use farm_core::compare::{CompareEntry, CompareMode, CompareOptions, Status, compare};
use farm_core::platform::name_key;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Component, PathBuf};

const MODES: [(CompareMode, &str); 3] = [
    (CompareMode::SizeTime, "Size and time"),
    (CompareMode::Size, "Size"),
    (CompareMode::Content, "Content"),
];

const DIRECTIONS: [(SyncDirection, &str); 3] = [
    (SyncDirection::Both, "Both ways"),
    (SyncDirection::LeftToRight, "Left to right"),
    (SyncDirection::RightToLeft, "Right to left"),
];

/// Settings of a synchronisation that waits for its comparison.
#[derive(Debug, Clone, Copy)]
pub struct SyncRequest {
    direction: SyncDirection,
    trash_orphans: bool,
}

/// A comparison running on a worker.
pub struct CompareTool {
    task: Task<(), io::Result<Vec<CompareEntry>>>,
    sync: Option<SyncRequest>,
    left: PathBuf,
    right: PathBuf,
}

impl CompareTool {
    /// Whether a synchronisation preview follows the comparison.
    pub fn for_sync(&self) -> bool {
        self.sync.is_some()
    }
}

/// The synchronisation preview.
pub struct SyncDialog {
    /// Planned items; each can be switched between its choices.
    pub items: Vec<SyncItem>,
    /// Highlighted row.
    pub cursor: usize,
    /// Left directory.
    pub left: PathBuf,
    /// Right directory.
    pub right: PathBuf,
}

/// The top-level name an entry of a (possibly recursive) comparison
/// belongs to.
fn top_name(entry: &CompareEntry) -> Option<OsString> {
    match entry.rel.components().next()? {
        Component::Normal(name) => Some(name.to_os_string()),
        _ => None,
    }
}

/// Names to select on each side (as [`name_key`]s): missing on the other
/// side, newer, or different.
fn selections(entries: &[CompareEntry]) -> [HashSet<OsString>; 2] {
    let mut out = [HashSet::new(), HashSet::new()];
    for entry in entries {
        let sides: &[usize] = match entry.status {
            Status::LeftOnly | Status::LeftNewer => &[0],
            Status::RightOnly | Status::RightNewer => &[1],
            Status::Different => &[0, 1],
            Status::Same => &[],
        };
        if let Some(name) = top_name(entry) {
            for &side in sides {
                out[side].insert(name_key(&name));
            }
        }
    }
    out
}

fn summary(entries: &[CompareEntry]) -> String {
    let count = |s: Status| entries.iter().filter(|e| e.status == s).count();
    let parts = [
        (count(Status::LeftOnly), "only left"),
        (count(Status::RightOnly), "only right"),
        (count(Status::LeftNewer), "newer left"),
        (count(Status::RightNewer), "newer right"),
        (count(Status::Different), "different"),
    ];
    let differing: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
    if differing.is_empty() {
        "Compare: the folders are identical".into()
    } else {
        format!("Compare: {}", differing.join(", "))
    }
}

fn check(label: &str) -> Control {
    Control::Check {
        label: label.into(),
        checked: false,
    }
}

fn mode_choice() -> Control {
    Control::Choice {
        label: "Compare by:".into(),
        options: MODES.iter().map(|m| m.1).collect(),
        index: 0,
    }
}

impl App {
    pub(super) fn compare_dialog(&mut self) {
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::Tool(ToolForm::Compare),
            "Compare folders",
            vec![mode_choice(), check("Include subfolders")],
        )));
    }

    pub(super) fn sync_dialog(&mut self) {
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::Tool(ToolForm::Sync),
            "Synchronize folders",
            vec![
                Control::Choice {
                    label: "Direction:".into(),
                    options: DIRECTIONS.iter().map(|d| d.1).collect(),
                    index: 0,
                },
                mode_choice(),
                check("Include subfolders"),
                check("Trash files missing on the source side (one way only)"),
            ],
        )));
    }

    fn compare_options(form: &Form, mode_choice: usize) -> CompareOptions {
        CompareOptions {
            mode: MODES[form.choice(mode_choice) % MODES.len()].0,
            recursive: form.checked(0),
        }
    }

    pub(super) fn submit_compare_form(&mut self, form: &Form) {
        self.start_compare(Self::compare_options(form, 0), None);
    }

    pub(super) fn submit_sync_form(&mut self, form: &Form) {
        let request = SyncRequest {
            direction: DIRECTIONS[form.choice(0) % DIRECTIONS.len()].0,
            trash_orphans: form.checked(1),
        };
        self.start_compare(Self::compare_options(form, 1), Some(request));
    }

    /// Compares the two panels' directories on a worker.
    pub(super) fn start_compare(&mut self, options: CompareOptions, sync: Option<SyncRequest>) {
        let left = self.panels[0].cwd().to_path_buf();
        let right = self.panels[1].cwd().to_path_buf();
        if left == right {
            self.error("Both panels show the same folder");
            return;
        }
        let (l, r) = (left.clone(), right.clone());
        let task = Task::spawn("compare", move |cancel, _| compare(&l, &r, options, cancel));
        match task {
            Ok(task) => {
                self.tool = Some(Tool::Compare(CompareTool {
                    task,
                    sync,
                    left,
                    right,
                }))
            }
            Err(err) => self.error(format!("Cannot start comparing: {err}")),
        }
    }

    pub(super) fn poll_compare(&mut self, tool: &mut CompareTool) -> bool {
        let entries = match tool.task.poll() {
            Polled::Running(_) => return true,
            Polled::Lost => {
                self.error("The comparison stopped unexpectedly");
                return false;
            }
            Polled::Done(Err(err)) => {
                self.error(format!("Compare: {err}"));
                return false;
            }
            Polled::Done(Ok(entries)) => entries,
        };
        self.dirty = true;
        match tool.sync {
            None => {
                let [left, right] = selections(&entries);
                self.panels[0].select_where(|e| left.contains(&name_key(&e.file_name)));
                self.panels[1].select_where(|e| right.contains(&name_key(&e.file_name)));
                self.info(summary(&entries));
            }
            Some(request) => {
                let items = plan_sync(&entries, request.direction, request.trash_orphans);
                if items.is_empty() {
                    self.info("The folders are already in sync");
                } else {
                    self.tool = Some(Tool::Sync(SyncDialog {
                        items,
                        cursor: 0,
                        left: tool.left.clone(),
                        right: tool.right.clone(),
                    }));
                }
            }
        }
        false
    }

    pub(super) fn sync_key(&mut self, dialog: &mut SyncDialog, key: KeyEvent) -> bool {
        let last = dialog.items.len().saturating_sub(1);
        let page = usize::from(self.size.1.saturating_sub(8)).max(1);
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Up => dialog.cursor = dialog.cursor.saturating_sub(1),
            KeyCode::Down => dialog.cursor = (dialog.cursor + 1).min(last),
            KeyCode::PageUp => dialog.cursor = dialog.cursor.saturating_sub(page),
            KeyCode::PageDown => dialog.cursor = (dialog.cursor + page).min(last),
            KeyCode::Home => dialog.cursor = 0,
            KeyCode::End => dialog.cursor = last,
            KeyCode::Char(' ') | KeyCode::Insert => {
                if let Some(item) = dialog.items.get_mut(dialog.cursor) {
                    item.cycle();
                }
            }
            KeyCode::Enter => {
                let jobs = sync_jobs(&dialog.items, &dialog.left, &dialog.right);
                if jobs.is_empty() {
                    self.info("Nothing to synchronize");
                } else {
                    let n = jobs.len();
                    for (spec, policy) in jobs {
                        self.submit_job(spec, policy);
                    }
                    self.panels[0].clear_selection();
                    self.panels[1].clear_selection();
                    self.info(format!("Synchronizing: {n} job(s) queued"));
                }
                return false;
            }
            _ => {}
        }
        true
    }
}
