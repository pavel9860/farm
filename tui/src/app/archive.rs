//! Archives on the panels: opening one as a folder (Enter on an archive
//! name, Ctrl+PgDn on any file), viewing and opening the files inside,
//! quick view, refusing changes (archives are read-only). Reading an
//! archive runs on a worker thread; Esc cancels it. Files on an SFTP host
//! are viewed, opened and previewed the same way, through a temporary
//! copy; archives on a host are not opened.

use super::App;
use super::quickview::QuickViewContent;
use crate::event::Effect;
use crate::keymap::Action;
use farm_core::associate::Association;
use farm_core::entry::EntryKind;
use farm_core::vfs::{Backend, Location, Vfs, has_archive_suffix, is_cancelled};
use farm_core::view::format_size;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// Largest entry quick view copies out of an archive.
const QUICK_VIEW_MAX: u64 = 64 << 20;

/// The archive state of the app: the shared [`Vfs`] and the reads running
/// for it. Dropping it removes the temporary copies.
#[derive(Default)]
pub(super) struct Archives {
    vfs: Vfs,
    /// A read the user asked for (open, view).
    task: Option<Task>,
    /// The read behind quick view.
    preview: Option<Task>,
}

impl Archives {
    /// The resolver shared with extraction jobs.
    pub(super) fn vfs(&self) -> &Vfs {
        &self.vfs
    }
}

impl Drop for Archives {
    fn drop(&mut self) {
        for task in [self.task.take(), self.preview.take()]
            .into_iter()
            .flatten()
        {
            task.cancel.store(true, Ordering::Relaxed);
        }
        self.vfs.clear();
    }
}

struct Task {
    cancel: Arc<AtomicBool>,
    rx: Receiver<io::Result<Output>>,
    goal: Goal,
}

enum Output {
    Backend(Arc<dyn Backend>),
    File(PathBuf),
}

enum Goal {
    /// Show the archive in panel `panel`, if it is still at `from`.
    Enter {
        panel: usize,
        archive: Location,
        from: PathBuf,
        name: String,
    },
    /// Open the copy in the viewer.
    View,
    /// Open the copy as its association says.
    Open,
    /// Preview the copy for the entry shown at this path.
    Preview(PathBuf),
}

fn spawn(
    vfs: &Vfs,
    goal: Goal,
    work: impl FnOnce(&Vfs, &AtomicBool) -> io::Result<Output> + Send + 'static,
) -> io::Result<Task> {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let vfs = vfs.clone();
    let flag = Arc::clone(&cancel);
    thread::Builder::new()
        .name("farm-archive".into())
        .spawn(move || {
            let _ = tx.send(work(&vfs, &flag));
        })?;
    Ok(Task { cancel, rx, goal })
}

/// Takes the result of `slot`'s task once it is ready.
fn take_ready(slot: &mut Option<Task>) -> Option<(Goal, io::Result<Output>)> {
    let task = slot.as_ref()?;
    let result = match task.rx.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(io::Error::other("the archive reader stopped")),
    };
    slot.take().map(|task| (task.goal, result))
}

fn read_only(what: &str) -> String {
    format!("{what}: archives are opened read-only")
}

impl App {
    /// Actions that act differently on or into archive panels. Returns
    /// whether `action` was dealt with.
    pub(super) fn archive_action(&mut self, action: Action) -> bool {
        let a = self.active;
        let here = self.panels[a].is_archive();
        let there = self.panels[1 - a].is_archive();
        let refusal = match action {
            Action::Cancel => return self.cancel_archive_read(),
            Action::Copy if here => {
                self.extract_dialog();
                return true;
            }
            Action::ArchiveAdd => {
                self.pack_dialog();
                return true;
            }
            Action::Edit | Action::EditExternal if here => "Cannot edit a file inside an archive",
            Action::Move | Action::Rename | Action::MultiRename | Action::EditorRename if here => {
                "Cannot move or rename inside an archive"
            }
            Action::CopyHere if here => "Cannot copy inside an archive",
            Action::Mkdir if here => "Cannot make a folder inside an archive",
            Action::Trash | Action::Delete if here => "Cannot delete inside an archive",
            Action::Attributes if here => "Cannot change attributes inside an archive",
            Action::Link if here || there => "Cannot make links in an archive",
            Action::Copy | Action::Move if there => "Cannot copy or move into an archive",
            Action::Find if here => "Find does not search inside archives yet",
            Action::Compare if here || there => "Compare does not work on archives yet",
            _ => return false,
        };
        let text = if matches!(action, Action::Find | Action::Compare) {
            refusal.to_owned()
        } else {
            read_only(refusal)
        };
        self.error_box("Archive", text);
        true
    }

    /// Enter (or, with `any_file`, Ctrl+PgDn) on the cursor row when an
    /// archive is involved: opens archives as folders and opens files
    /// inside archives. Returns whether the row was dealt with.
    pub(super) fn archive_open(&mut self, any_file: bool) -> bool {
        let a = self.active;
        let panel = &self.panels[a];
        let Some(entry) = panel.cursor_entry() else {
            return false;
        };
        if entry.is_parent || entry.is_dir() || entry.kind == EntryKind::Other {
            return false;
        }
        let looks = has_archive_suffix(&entry.file_name);
        let name = entry.name.clone();
        let loc = panel.location_of(&entry.path);
        if panel.is_remote() && any_file {
            self.error_box(
                "SFTP",
                "Archives on an SFTP host are not opened as folders; download it first".into(),
            );
            return true;
        }
        if (!looks || panel.is_remote()) && !any_file {
            if !panel.is_virtual() {
                return false;
            }
            self.start_read(Goal::Open, &name, move |vfs, cancel| {
                vfs.materialize(&loc, cancel).map(Output::File)
            });
            return true;
        }
        let goal = Goal::Enter {
            panel: a,
            archive: loc.clone(),
            from: panel.cwd().to_path_buf(),
            name: name.clone(),
        };
        self.start_read(goal, &name, move |vfs, cancel| {
            vfs.backend(&loc, cancel).map(Output::Backend)
        });
        true
    }

    /// F3 in an archive panel: views a file through a temporary copy, or
    /// totals a folder. Returns whether the row was dealt with.
    pub(super) fn archive_view(&mut self) -> bool {
        let panel = &self.panels[self.active];
        if !panel.is_virtual() {
            return false;
        }
        let Some(entry) = panel.cursor_entry().filter(|e| !e.is_parent) else {
            return true;
        };
        let name = entry.name.clone();
        let loc = panel.location_of(&entry.path);
        if entry.is_dir() && panel.is_remote() {
            self.info(format!(
                "{name}: folder sizes are not computed on SFTP hosts"
            ));
            return true;
        }
        if entry.is_dir() {
            let total = match (panel.archive_backend(), loc.inner()) {
                (Some(backend), Some(inner)) => backend.walk(inner).map(|items| {
                    let files = items.iter().filter(|(_, e)| !e.is_dir()).count();
                    let bytes: u64 = items.iter().map(|(_, e)| e.size).sum();
                    (files, bytes)
                }),
                _ => Err(io::Error::other("the archive is not open")),
            };
            match total {
                Ok((files, bytes)) => {
                    self.info(format!("{name}: {files} files, {}", format_size(bytes)));
                }
                Err(err) => self.error_box("View", format!("{name}: {err}")),
            }
            return true;
        }
        self.start_read(Goal::View, &name, move |vfs, cancel| {
            vfs.materialize(&loc, cancel).map(Output::File)
        });
        true
    }

    fn start_read(
        &mut self,
        goal: Goal,
        name: &str,
        work: impl FnOnce(&Vfs, &AtomicBool) -> io::Result<Output> + Send + 'static,
    ) {
        if let Some(old) = self.archives.task.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        match spawn(&self.archives.vfs, goal, work) {
            Ok(task) => {
                self.archives.task = Some(task);
                self.info(format!("Reading {name}… (Esc cancels)"));
            }
            Err(err) => self.error_box("Archive", format!("{name}: {err}")),
        }
    }

    /// Esc while an archive is being read: stops it.
    fn cancel_archive_read(&mut self) -> bool {
        let Some(task) = self.archives.task.take() else {
            return false;
        };
        task.cancel.store(true, Ordering::Relaxed);
        self.info("Cancelled");
        true
    }

    /// Whether an archive read the user asked for is running.
    pub fn archive_busy(&self) -> bool {
        self.archives.task.is_some()
    }

    /// Applies finished archive reads (called on every tick).
    pub(super) fn poll_archives(&mut self, fx: &mut Vec<Effect>) {
        self.poll_sftp();
        if let Some((goal, result)) = take_ready(&mut self.archives.task) {
            self.dirty = true;
            self.read_done(goal, result, fx);
        }
        if let Some((goal, result)) = take_ready(&mut self.archives.preview) {
            self.dirty = true;
            self.read_done(goal, result, fx);
        }
    }

    fn read_done(&mut self, goal: Goal, result: io::Result<Output>, fx: &mut Vec<Effect>) {
        if !matches!(goal, Goal::Preview(_)) {
            self.message = None;
        }
        match (goal, result) {
            (Goal::Preview(shown), result) => {
                if let Some(qv) = self.quick_view.as_mut()
                    && qv.path() == Some(shown.as_path())
                {
                    let content = match result {
                        Ok(Output::File(path)) => qv.open_file(&path),
                        Ok(Output::Backend(_)) => QuickViewContent::Empty,
                        Err(err) => QuickViewContent::Error(err.to_string()),
                    };
                    qv.show(shown, content);
                }
            }
            (_, Err(err)) if is_cancelled(&err) => {}
            (Goal::Enter { name, .. }, Err(err)) => {
                self.error_box("Open archive", format!("{name}: {err}"));
            }
            (_, Err(err)) => self.error_box("Archive", err.to_string()),
            (
                Goal::Enter {
                    panel,
                    archive,
                    from,
                    name,
                },
                Ok(Output::Backend(backend)),
            ) => {
                if self.panels[panel].cwd() != from {
                    return;
                }
                match self.panels[panel].open_archive(archive, backend) {
                    Ok(()) => self.after_dir_change(panel),
                    Err(err) => self.error_box("Open archive", format!("{name}: {err}")),
                }
            }
            (Goal::View, Ok(Output::File(path))) => self.open_viewer(path),
            (Goal::Open, Ok(Output::File(path))) => self.open_copy(path, fx),
            _ => {}
        }
    }

    /// Opens a temporary copy of an archived file by its association.
    fn open_copy(&mut self, path: PathBuf, fx: &mut Vec<Effect>) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        match self.associations.resolve(name) {
            Association::InternalViewer => self.open_viewer(path),
            Association::SystemDefault => fx.push(Effect::OpenSystem { path }),
            Association::ExternalCommand(template) => {
                match self.expand_command(template, Some(&path)) {
                    Ok(cmd) => fx.push(Effect::RunShell {
                        cmd,
                        cwd: self.active_panel().host_dir().to_path_buf(),
                    }),
                    Err(err) => self.error_box("Open", err.to_string()),
                }
            }
        }
    }

    /// Keeps quick view on an archive entry up to date: folders are
    /// summed from the index, files are copied out in the background.
    pub(super) fn sync_archive_preview(&mut self) {
        let panel = &self.panels[self.active];
        let Some(qv) = self.quick_view.as_mut() else {
            return;
        };
        if !panel.is_virtual() {
            return;
        }
        let Some(entry) = panel.cursor_entry().filter(|e| !e.is_parent) else {
            return;
        };
        if qv.path() == Some(entry.path.as_path()) {
            return;
        }
        if let Some(old) = self.archives.preview.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        let shown = entry.path.clone();
        let loc = panel.location_of(&shown);
        let content = if entry.is_dir() && panel.is_remote() {
            match (panel.remote_backend(), loc.backend_path()) {
                (Some(backend), Some(path)) => match backend.read_dir_cached(path) {
                    Ok(items) => QuickViewContent::Dir {
                        items: items.len() as u64,
                        bytes: items.iter().filter(|e| !e.is_dir()).map(|e| e.size).sum(),
                    },
                    Err(_) => QuickViewContent::Empty,
                },
                _ => QuickViewContent::Empty,
            }
        } else if entry.is_dir() {
            match (panel.archive_backend(), loc.inner()) {
                (Some(backend), Some(inner)) => match backend.read_dir(inner) {
                    Ok(items) => QuickViewContent::Dir {
                        items: items.len() as u64,
                        bytes: items.iter().filter(|e| !e.is_dir()).map(|e| e.size).sum(),
                    },
                    Err(err) => QuickViewContent::Error(err.to_string()),
                },
                _ => QuickViewContent::Empty,
            }
        } else if entry.size > QUICK_VIEW_MAX {
            QuickViewContent::Error(format!(
                "{} is too large to preview here; F3 views it",
                format_size(entry.size)
            ))
        } else {
            match spawn(
                &self.archives.vfs,
                Goal::Preview(shown.clone()),
                move |vfs, cancel| {
                    vfs.materialize_capped(&loc, Some(QUICK_VIEW_MAX), cancel)
                        .map(Output::File)
                },
            ) {
                Ok(task) => {
                    self.archives.preview = Some(task);
                    QuickViewContent::Error("reading…".into())
                }
                Err(err) => QuickViewContent::Error(err.to_string()),
            }
        };
        qv.show(shown, content);
    }
}
