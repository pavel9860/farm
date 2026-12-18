//! Per-job worker state: event emission, progress throttling, and the
//! blocking question/answer round-trips for conflicts and errors.

use super::{
    ConflictAnswer, ConflictPolicy, ConflictResolution, ErrorAnswer, JobEvent, JobId, JobReport,
    JobSpec, Phase, Progress,
};
use crate::undo::UndoOp;
use std::fs::Metadata;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

/// Minimum interval between two throttled progress events of one job.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// Message from the manager to a worker.
pub(crate) enum Reply {
    Conflict(ConflictResolution),
    Error(ErrorAnswer),
    Cancel,
}

/// What a step that may need the user's input decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    /// The step completed.
    Done,
    /// The item was skipped (by answer, policy or recorded error).
    Skipped,
    /// The job must stop: cancelled or aborted.
    Stop,
}

/// Resolution of a destination conflict.
pub(crate) enum Resolved {
    /// Write to this path, replacing any file already there when the bool
    /// is true.
    Write(PathBuf, bool),
    Skip,
    Stop,
}

/// What to do about an existing destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Replace it.
    Overwrite,
    /// Write under a free numbered name instead.
    RenameNew,
    /// Leave it and skip the source.
    Skip,
    /// The job must stop.
    Stop,
}

/// Size and time of a conflict's source (or destination).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceInfo {
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

pub(crate) struct Ctx {
    id: JobId,
    events: Sender<JobEvent>,
    replies: Receiver<Reply>,
    cancel: Arc<AtomicBool>,
    pub progress: Progress,
    /// Steps reversing the work done so far, reported as [`JobReport::undo`].
    pub undo: Vec<UndoOp>,
    last_emit: Option<Instant>,
    policy: ConflictPolicy,
    skip_all: bool,
    skipped: u64,
    errors: Vec<(PathBuf, String)>,
    started: Instant,
}

/// Runs `spec` to completion on the current thread, ending with exactly
/// one `Finished` event, even if the job panics.
pub(crate) fn run_job(
    id: JobId,
    spec: JobSpec,
    policy: ConflictPolicy,
    events: Sender<JobEvent>,
    replies: Receiver<Reply>,
    cancel: Arc<AtomicBool>,
) {
    // Undo must never replace anything, whatever the caller asked for.
    let policy = match spec {
        JobSpec::Undo { .. } => ConflictPolicy::Skip,
        _ => policy,
    };
    let mut ctx = Ctx {
        id,
        events,
        replies,
        cancel,
        progress: Progress::default(),
        undo: Vec::new(),
        last_emit: None,
        policy,
        skip_all: false,
        skipped: 0,
        errors: Vec::new(),
        started: Instant::now(),
    };
    ctx.emit_now();
    let outcome = catch_unwind(AssertUnwindSafe(|| match spec {
        JobSpec::Copy { sources, dest } => super::transfer::run(&mut ctx, &sources, &dest, false),
        JobSpec::Move { sources, dest } => super::transfer::run(&mut ctx, &sources, &dest, true),
        JobSpec::Delete { paths } => super::remove::run_delete(&mut ctx, &paths),
        JobSpec::Trash { paths } => super::remove::run_trash(&mut ctx, &paths),
        JobSpec::Undo { batch } => super::revert::run(&mut ctx, batch),
        JobSpec::Extract { vfs, sources, dest } => {
            super::extract::run(&mut ctx, &vfs, &sources, &dest)
        }
        JobSpec::Pack {
            sources,
            dest,
            format,
        } => super::pack::run(&mut ctx, &sources, &dest, format),
        JobSpec::Upload { vfs, sources, dest } => {
            super::upload::run(&mut ctx, &vfs, &sources, &dest)
        }
        JobSpec::RemoteDelete { vfs, paths } => super::remote::delete(&mut ctx, &vfs, &paths),
        JobSpec::RemoteMkdir { vfs, dir } => super::remote::mkdir(&mut ctx, &vfs, &dir),
        JobSpec::RemoteRename { vfs, from, to } => {
            super::remote::rename(&mut ctx, &vfs, &from, &to)
        }
    }));
    if outcome.is_err() {
        ctx.errors
            .push((PathBuf::new(), "internal error: the job panicked".into()));
    }
    ctx.finish();
}

impl Ctx {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Ends the job as cancelled after a failure that was already
    /// recorded.
    pub fn stop_job(&self) {
        self.stop();
    }

    /// The job's cancel flag, for readers that check it themselves.
    pub fn cancel_flag(&self) -> &Arc<AtomicBool> {
        &self.cancel
    }

    fn send(&self, event: JobEvent) {
        // A dropped manager means nobody listens; the job winds down via
        // the cancel flag it set on drop.
        let _ = self.events.send(event);
    }

    /// Emits the current progress unconditionally.
    pub fn emit_now(&mut self) {
        self.last_emit = Some(Instant::now());
        self.send(JobEvent::Progress {
            id: self.id,
            progress: self.progress.clone(),
        });
    }

    /// Emits the current progress unless one was emitted recently.
    pub fn tick(&mut self) {
        if self
            .last_emit
            .is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL)
        {
            self.emit_now();
        }
    }

    /// Switches to the running phase and announces it.
    pub fn start_running(&mut self) {
        self.progress.phase = Phase::Running;
        self.emit_now();
    }

    /// Records a failure without asking and counts the item as skipped.
    pub fn record_skip(&mut self, path: &Path, message: String) {
        self.errors.push((path.to_path_buf(), message));
        self.skipped += 1;
    }

    /// Counts an item skipped without an error.
    pub fn count_skip(&mut self) {
        self.skipped += 1;
    }

    /// Records a failure that ends the job before any work.
    pub fn refuse(&mut self, path: &Path, message: String) {
        self.errors.push((path.to_path_buf(), message));
    }

    fn finish(mut self) {
        self.progress.current = None;
        self.emit_now();
        let report = JobReport {
            files_done: self.progress.files_done,
            bytes_done: self.progress.bytes_done,
            skipped: self.skipped,
            errors: std::mem::take(&mut self.errors),
            cancelled: self.cancelled(),
            elapsed: self.started.elapsed(),
            undo: std::mem::take(&mut self.undo),
        };
        self.send(JobEvent::Finished {
            id: self.id,
            report,
        });
    }

    /// Discards answers that arrived for an earlier question. Returns
    /// false if a cancel was among them.
    fn drain_stale_replies(&mut self) -> bool {
        while let Ok(reply) = self.replies.try_recv() {
            if matches!(reply, Reply::Cancel) {
                self.stop();
            }
        }
        !self.cancelled()
    }

    /// Blocks for the next reply; `None` means the job must stop.
    fn next_reply(&mut self) -> Option<Reply> {
        match self.replies.recv() {
            Ok(Reply::Cancel) | Err(_) => {
                self.stop();
                None
            }
            Ok(reply) => Some(reply),
        }
    }

    /// Runs `op` until it succeeds or the error is skipped or stops the
    /// job, asking the user per [`ErrorAnswer`]. `what` prefixes the error
    /// message, e.g. "cannot create directory".
    pub fn attempt<T>(
        &mut self,
        path: &Path,
        what: &str,
        mut op: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> Result<T, Flow> {
        loop {
            match op(self) {
                Ok(value) => return Ok(value),
                Err(err) => match self.on_error(path, format!("{what}: {err}")) {
                    ErrorAnswer::Retry => continue,
                    ErrorAnswer::Abort => return Err(Flow::Stop),
                    ErrorAnswer::Skip | ErrorAnswer::SkipAll => return Err(Flow::Skipped),
                },
            }
        }
    }

    /// Decides what to do about a failure; records it unless retried.
    fn on_error(&mut self, path: &Path, message: String) -> ErrorAnswer {
        if self.cancelled() {
            self.errors.push((path.to_path_buf(), message));
            return ErrorAnswer::Abort;
        }
        if self.skip_all {
            self.record_skip(path, message);
            return ErrorAnswer::SkipAll;
        }
        if !self.drain_stale_replies() {
            self.errors.push((path.to_path_buf(), message));
            return ErrorAnswer::Abort;
        }
        self.send(JobEvent::Error {
            id: self.id,
            path: path.to_path_buf(),
            message: message.clone(),
        });
        let answer = loop {
            match self.next_reply() {
                None => break ErrorAnswer::Abort,
                Some(Reply::Error(answer)) => break answer,
                Some(_) => continue,
            }
        };
        match answer {
            ErrorAnswer::Retry => {}
            ErrorAnswer::Skip => self.record_skip(path, message),
            ErrorAnswer::SkipAll => {
                self.skip_all = true;
                self.record_skip(path, message);
            }
            ErrorAnswer::Abort => {
                self.stop();
                self.errors.push((path.to_path_buf(), message));
            }
        }
        answer
    }

    /// Decides how to write `src` given that the file `dest` exists.
    pub fn resolve_conflict(
        &mut self,
        src: &Path,
        src_meta: &Metadata,
        dest: &Path,
        dest_meta: &Metadata,
    ) -> io::Result<Resolved> {
        let src_info = SourceInfo {
            size: src_meta.len(),
            modified: src_meta.modified().ok(),
        };
        self.resolve_conflict_with(src, src_info, dest, dest_meta)
    }

    /// [`resolve_conflict`](Self::resolve_conflict) for a source that is
    /// not a local file (an archive entry).
    pub fn resolve_conflict_with(
        &mut self,
        src: &Path,
        src_info: SourceInfo,
        dest: &Path,
        dest_meta: &Metadata,
    ) -> io::Result<Resolved> {
        let dest_info = SourceInfo {
            size: dest_meta.len(),
            modified: dest_meta.modified().ok(),
        };
        Ok(match self.decide_conflict(src, src_info, dest, dest_info) {
            Decision::Overwrite => Resolved::Write(dest.to_path_buf(), true),
            Decision::Skip => Resolved::Skip,
            Decision::Stop => Resolved::Stop,
            Decision::RenameNew => {
                let dir = dest.parent().unwrap_or(Path::new("."));
                let name = dest.file_name().unwrap_or(dest.as_os_str());
                Resolved::Write(crate::fileops::free_numbered_path(dir, name)?, false)
            }
        })
    }

    /// Decides what to do about an existing destination described by
    /// `dest_info` (local or remote), per the policy or by asking.
    pub fn decide_conflict(
        &mut self,
        src: &Path,
        src_info: SourceInfo,
        dest: &Path,
        dest_info: SourceInfo,
    ) -> Decision {
        let choice = match self.policy {
            ConflictPolicy::Ask => match self.ask_conflict(src, src_info, dest, dest_info) {
                Some(answer) => answer,
                None => return Decision::Stop,
            },
            ConflictPolicy::Overwrite => ConflictAnswer::Overwrite,
            ConflictPolicy::Skip => ConflictAnswer::Skip,
            ConflictPolicy::OverwriteIfNewer => ConflictAnswer::OverwriteIfNewer,
            ConflictPolicy::RenameNew => ConflictAnswer::RenameNew,
        };
        let src_newer = || match (src_info.modified, dest_info.modified) {
            (Some(s), Some(d)) => s > d,
            _ => false,
        };
        match choice {
            ConflictAnswer::Overwrite => Decision::Overwrite,
            ConflictAnswer::OverwriteIfNewer if src_newer() => Decision::Overwrite,
            ConflictAnswer::Skip | ConflictAnswer::OverwriteIfNewer => Decision::Skip,
            ConflictAnswer::RenameNew => Decision::RenameNew,
            ConflictAnswer::Cancel => {
                self.stop();
                Decision::Stop
            }
        }
    }

    /// Emits a conflict and waits; `None` means the job must stop.
    fn ask_conflict(
        &mut self,
        src: &Path,
        src_info: SourceInfo,
        dest: &Path,
        dest_info: SourceInfo,
    ) -> Option<ConflictAnswer> {
        if !self.drain_stale_replies() {
            return None;
        }
        self.send(JobEvent::Conflict {
            id: self.id,
            src: src.to_path_buf(),
            dest: dest.to_path_buf(),
            src_size: src_info.size,
            src_modified: src_info.modified,
            dest_size: dest_info.size,
            dest_modified: dest_info.modified,
        });
        let resolution = loop {
            match self.next_reply()? {
                Reply::Conflict(r) => break r,
                _ => continue,
            }
        };
        if resolution.apply_to_all {
            self.policy = match resolution.answer {
                ConflictAnswer::Overwrite => ConflictPolicy::Overwrite,
                ConflictAnswer::Skip => ConflictPolicy::Skip,
                ConflictAnswer::OverwriteIfNewer => ConflictPolicy::OverwriteIfNewer,
                ConflictAnswer::RenameNew => ConflictPolicy::RenameNew,
                ConflictAnswer::Cancel => ConflictPolicy::Ask,
            };
        }
        if resolution.answer == ConflictAnswer::Cancel {
            self.stop();
            return None;
        }
        Some(resolution.answer)
    }
}
