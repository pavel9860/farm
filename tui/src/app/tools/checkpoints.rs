//! Checkpoints (Ctrl+F10), the list of changes since one (Ctrl+F11) with
//! restore, and diffs (Alt+F3): what other programs did to a folder, and
//! how to put it back. Disk work runs on workers.

use super::Tool;
use super::task::{Polled, Task};
use crate::app::App;
use crate::keymap::Action;
use chrono::{DateTime, Local};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::checkpoint::{self, Change, ChangeKind, Checkpoint, Options, changes, create};
use farm_core::config::SafetyConfig;
use farm_core::diff::diff_files;
use farm_core::git;
use farm_core::jobs::{ConflictPolicy, JobId, JobSpec};
use farm_core::protect::Guard;
use farm_core::view::format_size;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// State shared by the safety features.
#[derive(Default)]
pub struct SafetyState {
    /// What farm refuses to delete, trash or move away.
    pub guard: Guard,
    pub(crate) data_dir: Option<PathBuf>,
    chain: Option<RestoreChain>,
    pub(crate) back: Option<Box<ChangesDialog>>,
    diff: Option<DiffJob>,
}

/// Copies that wait for the trash job that clears their way.
struct RestoreChain {
    trash: JobId,
    then: Vec<JobSpec>,
}

struct DiffJob {
    task: Task<(), io::Result<(String, String)>>,
}

/// A checkpoint being taken.
pub struct CheckpointTool {
    task: Task<u64, io::Result<Checkpoint>>,
    root: PathBuf,
    entries: u64,
}

impl CheckpointTool {
    /// The folder being snapshotted.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Entries taken so far.
    pub fn entries(&self) -> u64 {
        self.entries
    }
}

/// A checkpoint being compared with its folder.
pub struct ScanTool {
    task: Task<(), io::Result<Vec<Change>>>,
    checkpoint: Checkpoint,
}

/// The changes since a checkpoint.
pub struct ChangesDialog {
    /// The checkpoint compared with.
    pub checkpoint: Checkpoint,
    /// Changed entries.
    pub items: Vec<Change>,
    /// Entries marked for restore.
    pub marked: HashSet<usize>,
    /// Highlighted row.
    pub cursor: usize,
}

impl ChangesDialog {
    /// "2024-05-01 12:30" in local time.
    pub fn taken(&self) -> String {
        DateTime::<Local>::from(self.checkpoint.created)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }
}

fn options(config: &SafetyConfig) -> Options {
    Options {
        copy_below: config.checkpoint_copy_below,
        ignore: config
            .checkpoint_ignore
            .iter()
            .map(OsString::from)
            .collect(),
        ..Options::default()
    }
}

impl App {
    /// Where checkpoints are kept.
    fn checkpoint_store(&self) -> Result<PathBuf, String> {
        let configured = self.settings.config.safety.checkpoint_dir.trim();
        if configured.is_empty() {
            return self
                .safety
                .data_dir
                .as_ref()
                .map(|d| d.join("checkpoints"))
                .ok_or_else(|| "no data folder; set [safety] checkpoint_dir".to_owned());
        }
        match (configured.strip_prefix('~'), self.home.as_deref()) {
            (Some(rest), Some(home)) => Ok(home.join(rest.trim_start_matches(['/', '\\']))),
            _ => Ok(PathBuf::from(configured)),
        }
    }

    /// The active panel's folder, if it is a plain local one.
    fn local_cwd(&mut self, what: &str) -> Option<PathBuf> {
        let panel = self.active_panel();
        if panel.is_virtual() {
            self.error(format!("{what} works on local folders only"));
            return None;
        }
        Some(panel.cwd().to_path_buf())
    }

    /// Runs one of the safety commands bound to a key.
    pub(in crate::app) fn safety_action(&mut self, action: Action) {
        match action {
            Action::Checkpoint => self.start_checkpoint(),
            Action::Changes => self.start_changes(),
            Action::Diff => self.start_diff_cursor(),
            _ => {}
        }
    }

    /// Ctrl+F10: snapshots the active panel's folder.
    pub(super) fn start_checkpoint(&mut self) {
        let Some(root) = self.local_cwd("Checkpoint") else {
            return;
        };
        let store = match self.checkpoint_store() {
            Ok(store) => store,
            Err(why) => return self.error_box("Checkpoint", why),
        };
        let config = self.settings.config.safety.clone();
        let (from, keep) = (root.clone(), config.checkpoints_keep);
        let task = Task::spawn("checkpoint", move |cancel, progress| {
            let cp = create(&from, &store, &options(&config), cancel, progress)?;
            checkpoint::prune(&store, &cp.root, keep);
            Ok(cp)
        });
        match task {
            Ok(task) => {
                self.tool = Some(Tool::Checkpoint(CheckpointTool {
                    task,
                    root,
                    entries: 0,
                }))
            }
            Err(err) => self.error(format!("Cannot start the checkpoint: {err}")),
        }
    }

    pub(super) fn poll_checkpoint(&mut self, tool: &mut CheckpointTool) -> bool {
        match tool.task.poll() {
            Polled::Running(progress) => {
                if let Some(n) = progress {
                    tool.entries = n;
                    self.dirty = true;
                }
                true
            }
            Polled::Done(Ok(cp)) => {
                self.dirty = true;
                self.info(format!(
                    "Checkpoint saved: {} entries, {} copied (Ctrl+F11 lists changes)",
                    cp.entries,
                    format_size(cp.copied)
                ));
                false
            }
            Polled::Done(Err(err)) => {
                self.error_box("Checkpoint", format!("{}: {err}", tool.root.display()));
                false
            }
            Polled::Lost => {
                self.error("The checkpoint stopped unexpectedly");
                false
            }
        }
    }

    /// Ctrl+F11: lists what changed in the active folder since the newest
    /// checkpoint that covers it.
    pub(super) fn start_changes(&mut self) {
        let Some(here) = self.local_cwd("Changes") else {
            return;
        };
        let store = match self.checkpoint_store() {
            Ok(store) => store,
            Err(why) => return self.error_box("Changes", why),
        };
        let here = here.canonicalize().unwrap_or(here);
        let Some(cp) = checkpoint::covering(&store, &here) else {
            return self.error("No checkpoint of this folder: Ctrl+F10 takes one");
        };
        let scan = cp.clone();
        match Task::spawn("changes", move |cancel, _| changes(&scan, cancel)) {
            Ok(task) => {
                self.tool = Some(Tool::Scan(ScanTool {
                    task,
                    checkpoint: cp,
                }))
            }
            Err(err) => self.error(format!("Cannot look for changes: {err}")),
        }
    }

    pub(super) fn poll_scan(&mut self, tool: &mut ScanTool) -> bool {
        match tool.task.poll() {
            Polled::Running(_) => true,
            Polled::Done(Ok(items)) => {
                self.dirty = true;
                let dialog = ChangesDialog {
                    checkpoint: tool.checkpoint.clone(),
                    items,
                    marked: HashSet::new(),
                    cursor: 0,
                };
                if dialog.items.is_empty() {
                    self.info(format!("No changes since {}", dialog.taken()));
                } else {
                    self.tool = Some(Tool::Changes(Box::new(dialog)));
                }
                false
            }
            Polled::Done(Err(err)) => {
                self.error_box("Changes", err.to_string());
                false
            }
            Polled::Lost => {
                self.error("The comparison stopped unexpectedly");
                false
            }
        }
    }

    pub(super) fn changes_key(&mut self, dialog: &mut ChangesDialog, key: KeyEvent) -> bool {
        let last = dialog.items.len().saturating_sub(1);
        let page = usize::from(self.size.1.saturating_sub(8)).max(1);
        match key.code {
            KeyCode::Esc => return false,
            code if crate::app::scroll::move_cursor(&mut dialog.cursor, last, code, page) => {}
            KeyCode::Char(' ') | KeyCode::Insert => {
                if !dialog.marked.remove(&dialog.cursor) {
                    dialog.marked.insert(dialog.cursor);
                }
                dialog.cursor = (dialog.cursor + 1).min(last);
            }
            KeyCode::Enter | KeyCode::F(3) => return !self.view_change(dialog),
            KeyCode::F(5) => {
                self.restore(dialog);
                return false;
            }
            _ => {}
        }
        true
    }

    /// Starts the diff of the highlighted change. Returns whether the
    /// dialog was handed over (the diff viewer comes back to it).
    fn view_change(&mut self, dialog: &ChangesDialog) -> bool {
        let Some(change) = dialog.items.get(dialog.cursor) else {
            return false;
        };
        if change.is_dir {
            self.info(format!(
                "{}: a folder; mark it and press F5 to restore",
                change.rel.display()
            ));
            return false;
        }
        let (then, now) = (
            dialog.checkpoint.tree().join(&change.rel),
            dialog.checkpoint.root.join(&change.rel),
        );
        let rel = change.rel.display().to_string();
        let kind = change.kind;
        let task = Task::once("diff", move || {
            let old = (kind != ChangeKind::Added).then_some(then.as_path());
            let new = (kind != ChangeKind::Deleted).then_some(now.as_path());
            diff_files(
                old,
                new,
                &format!("checkpoint/{rel}"),
                &format!("now/{rel}"),
            )
            .map(|text| (rel.clone(), text))
        });
        match task {
            Ok(task) => {
                self.safety.diff = Some(DiffJob { task });
                self.safety.back = Some(Box::new(ChangesDialog {
                    checkpoint: dialog.checkpoint.clone(),
                    items: dialog.items.clone(),
                    marked: dialog.marked.clone(),
                    cursor: dialog.cursor,
                }));
                self.info("Reading the diff…");
                true
            }
            Err(err) => {
                self.error(format!("Cannot start the diff: {err}"));
                false
            }
        }
    }

    /// Alt+F3: the diff of the file under the cursor against git's HEAD,
    /// or, outside git or without changes, against the newest checkpoint.
    pub(super) fn start_diff_cursor(&mut self) {
        let Some(_) = self.local_cwd("Diff") else {
            return;
        };
        let Some(entry) = self
            .active_panel()
            .cursor_entry()
            .filter(|e| !e.is_parent && !e.is_dir())
        else {
            return self.error("Diff needs a file under the cursor");
        };
        let file = entry.path.clone();
        let store = self.checkpoint_store().ok();
        let task = Task::spawn("diff", move |cancel, _| {
            let name = file.display().to_string();
            if let Some(text) = git::diff(&file, GIT_TIMEOUT, cancel)?
                && !text.is_empty()
            {
                return Ok((name, text));
            }
            let cp = store.and_then(|s| {
                checkpoint::covering(&s, &file.canonicalize().unwrap_or(file.clone()))
            });
            let Some(cp) = cp else {
                return Ok((
                    name,
                    "No changes against git HEAD, and no checkpoint covers this file.\n".into(),
                ));
            };
            let rel = file
                .canonicalize()
                .unwrap_or(file.clone())
                .strip_prefix(&cp.root)
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let then = cp.tree().join(&rel);
            let old = then.exists().then_some(then.as_path());
            let text = diff_files(old, Some(&file), "checkpoint", "now")?;
            Ok((name, text))
        });
        match task {
            Ok(task) => {
                self.safety.diff = Some(DiffJob { task });
                self.info("Reading the diff…");
            }
            Err(err) => self.error(format!("Cannot start the diff: {err}")),
        }
    }

    /// Opens the viewer when the diff in progress finishes.
    pub(in crate::app) fn poll_diff(&mut self) {
        let Some(job) = self.safety.diff.as_ref() else {
            return;
        };
        let result = match job.task.poll() {
            Polled::Running(_) => return,
            Polled::Done(result) => result,
            Polled::Lost => Err(io::Error::other("the diff stopped")),
        };
        self.safety.diff = None;
        self.dirty = true;
        self.message = None;
        match result {
            Ok((shown, text)) => {
                let name = Path::new(&shown)
                    .file_name()
                    .map_or_else(|| "changes".into(), |n| n.to_string_lossy().into_owned());
                match self
                    .doc_cache
                    .store(Path::new(&format!("{name}.diff")), &text)
                {
                    Ok(tmp) => self.open_viewer_as(tmp, PathBuf::from(format!("diff: {shown}"))),
                    Err(err) => self.error_box("Diff", err.to_string()),
                }
            }
            Err(err) => {
                self.error_box("Diff", err.to_string());
                self.reopen_changes();
            }
        }
    }

    /// Puts the changes list back after the diff viewer closes.
    pub(in crate::app) fn reopen_changes(&mut self) {
        if let Some(back) = self.safety.back.take() {
            self.tool = Some(Tool::Changes(back));
        }
    }

    /// F5 in the changes list: puts the checkpoint's version back. Files
    /// that were added or modified since go to the trash first; deleted
    /// and modified ones are copied from the checkpoint afterwards.
    fn restore(&mut self, dialog: &ChangesDialog) {
        let picked: Vec<&Change> = if dialog.marked.is_empty() {
            dialog.items.get(dialog.cursor).into_iter().collect()
        } else {
            dialog
                .items
                .iter()
                .enumerate()
                .filter(|(i, _)| dialog.marked.contains(i))
                .map(|(_, c)| c)
                .collect()
        };
        let (root, tree) = (&dialog.checkpoint.root, dialog.checkpoint.tree());
        let trash: Vec<PathBuf> = picked
            .iter()
            .filter(|c| c.kind != ChangeKind::Deleted)
            .map(|c| root.join(&c.rel))
            .collect();
        let mut by_parent: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
        for change in picked.iter().filter(|c| c.kind != ChangeKind::Added) {
            let mut parent = root.join(&change.rel);
            parent.pop();
            parent.push("");
            let source = tree.join(&change.rel);
            match by_parent.iter_mut().find(|(p, _)| *p == parent) {
                Some((_, sources)) => sources.push(source),
                None => by_parent.push((parent, vec![source])),
            }
        }
        let copies: Vec<JobSpec> = by_parent
            .into_iter()
            .map(|(dest, sources)| JobSpec::Copy { sources, dest })
            .collect();
        let n_trash = trash.len();
        let n_copy = picked
            .iter()
            .filter(|c| c.kind != ChangeKind::Added)
            .count();
        if trash.is_empty() {
            for spec in copies {
                self.submit_job(spec, ConflictPolicy::Ask);
            }
        } else if let Some(id) =
            self.submit_job(JobSpec::Trash { paths: trash }, ConflictPolicy::Ask)
        {
            self.safety.chain = Some(RestoreChain {
                trash: id,
                then: copies,
            });
        }
        self.info(format!(
            "Restoring: {n_trash} to the trash, {n_copy} copied back from the checkpoint"
        ));
    }

    /// Submits the copies that waited for trash job `id`, if it was one.
    pub(in crate::app) fn after_restore_trash(&mut self, id: JobId, cancelled: bool) {
        if self.safety.chain.as_ref().is_none_or(|c| c.trash != id) {
            return;
        }
        let Some(chain) = self.safety.chain.take() else {
            return;
        };
        if cancelled {
            return;
        }
        for spec in chain.then {
            self.submit_job(spec, ConflictPolicy::Ask);
        }
    }
}
