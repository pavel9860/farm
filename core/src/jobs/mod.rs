//! Background file-operation engine (OPS-002): copy, move, delete and
//! trash run on worker threads and report to the UI through [`JobEvent`]s,
//! so the UI thread never blocks on file I/O.
//!
//! # Threading model
//!
//! [`JobManager::submit`] hands a [`JobSpec`] to a worker thread. Workers
//! send events over one mpsc channel that the UI drains with
//! [`JobManager::try_events`] or [`JobManager::wait_event`]. When a worker
//! needs a decision (a [`JobEvent::Conflict`] or [`JobEvent::Error`]) it
//! blocks on its own reply channel until [`JobManager::answer_conflict`],
//! [`JobManager::answer_error`] or [`JobManager::cancel`] is called.
//!
//! With [`JobManager::set_serial`] on (the default), copy and move jobs run
//! one at a time on a shared lane thread, in submission order; parallel
//! copies to one disk are slower than serial ones. Delete and trash jobs
//! always start immediately on their own thread.
//!
//! # Job lifecycle
//!
//! Every job emits [`Phase::Scanning`] progress first (a cancellable
//! recursive count of files and bytes), then [`Phase::Running`] progress,
//! and always ends with exactly one [`JobEvent::Finished`]. Progress events
//! are throttled to about one per 50 ms per job, plus one at each phase
//! change and one carrying the final counts right before `Finished`.
//!
//! Copy and move jobs are validated before any work: copying or moving a
//! directory into itself or one of its subdirectories, or a file onto
//! itself, finishes the job immediately with the reason in
//! [`JobReport::errors`] and nothing touched.
//!
//! # Cancellation and partial state
//!
//! [`JobManager::cancel`] (or answering [`ConflictAnswer::Cancel`] or
//! [`ErrorAnswer::Abort`]) stops a job within one 1 MiB chunk and finishes
//! it with [`JobReport::cancelled`] set. After a cancelled copy or move:
//!
//! * every file that was completed stays at its destination, complete,
//!   with its permissions and modification time applied;
//! * the file in progress is never visible under its final name: data is
//!   written to a hidden temporary file in the destination directory
//!   (`.farm-part-*`) that is renamed into place only when complete, and
//!   that temporary file is removed on cancel and on error;
//! * destination directories created so far stay, possibly incomplete, and
//!   keep the permissions and times they were created with;
//! * a move never removes a source file before its copy is complete, and
//!   removes a source directory only when everything under it was moved,
//!   so after a cancelled move every item exists at the source, the
//!   destination, or (for an item moved by copy-then-delete whose source
//!   removal had not happened yet) both.
//!
//! A cancelled delete leaves whatever had not been removed yet; deletion of
//! each file is atomic. A cancelled trash job leaves the remaining items in
//! place. A cancelled undo job leaves the steps it had not reversed in
//! [`JobReport::undo`].
//!
//! # Platform notes
//!
//! On Linux and the BSDs, trashing follows the freedesktop.org Trash
//! specification (see [`trash`]); on macOS and Windows it delegates to the
//! platform recycle bin. Ownership, ACLs and extended attributes are not
//! copied.

#[cfg(unix)]
mod delete_at;
mod extract;
mod manager;
mod pack;
mod plan;
mod remote;
mod remove;
mod revert;
mod staging;
mod transfer;
pub mod trash;
mod upload;
mod worker;

use crate::undo::{UndoBatch, UndoOp};
use crate::vfs::{Location, Vfs};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub use manager::JobManager;
pub use pack::PackFormat;

/// Identifies a job submitted to a [`JobManager`]. Ids increase in
/// submission order and are never reused by one manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

/// What a job does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobSpec {
    /// Copy `sources` to `dest`. If `dest` is an existing directory (or
    /// ends with a path separator, or there are several sources) the
    /// sources go inside it under their own names, creating it if needed;
    /// otherwise the single source is copied as `dest`.
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    /// Move `sources` to `dest`, with the same destination rules as
    /// [`JobSpec::Copy`].
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    /// Delete `paths` permanently and recursively, without following
    /// symbolic links.
    Delete { paths: Vec<PathBuf> },
    /// Move `paths` to the trash (recycle bin).
    Trash { paths: Vec<PathBuf> },
    /// Reverse `batch`, last step first, never replacing an existing
    /// entry: if any path to restore to is occupied the job does nothing
    /// and reports it in [`JobReport::errors`]. Conflicts inside a merged
    /// directory are skipped whatever the policy.
    Undo { batch: UndoBatch },
    /// Extract `sources`, entries of one archive opened through `vfs`, to
    /// the local `dest`, with the same destination rules as
    /// [`JobSpec::Copy`]. Files go through temporary files renamed into
    /// place; nothing is written outside `dest`; symbolic links are
    /// created only when their target stays inside it; exceeding the
    /// [`Limits`](crate::vfs::Limits) of `vfs` stops the job.
    Extract {
        vfs: Vfs,
        sources: Vec<Location>,
        dest: PathBuf,
    },
    /// Create the archive `dest` in `format` from `sources` (stored under
    /// their own names, links not followed). Refused if `dest` exists;
    /// written to a temporary file renamed into place without replacing.
    Pack {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        format: PackFormat,
    },
    /// Upload local `sources` to the SFTP location `dest` (connected
    /// through `vfs`), with the same destination rules as
    /// [`JobSpec::Copy`]. Files go through temporary files renamed into
    /// place; links and special files are skipped.
    Upload {
        vfs: Vfs,
        sources: Vec<PathBuf>,
        dest: Location,
    },
    /// Delete SFTP `paths` (all on one host) recursively, never following
    /// links.
    RemoteDelete { vfs: Vfs, paths: Vec<Location> },
    /// Create the SFTP folder `dir` and its missing parents.
    RemoteMkdir { vfs: Vfs, dir: Location },
    /// Rename `from` to `to` on one SFTP host, never replacing anything.
    RemoteRename {
        vfs: Vfs,
        from: Location,
        to: Location,
    },
}

/// How a copy or move job treats a destination file that already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// Emit [`JobEvent::Conflict`] and wait for an answer.
    Ask,
    /// Replace the destination file.
    Overwrite,
    /// Leave the destination file and skip the source.
    Skip,
    /// Replace the destination only if the source was modified later.
    OverwriteIfNewer,
    /// Keep both: write the source as `name (1).ext`, `name (2).ext`, ...
    RenameNew,
}

/// Answer to a [`JobEvent::Conflict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAnswer {
    Overwrite,
    Skip,
    OverwriteIfNewer,
    RenameNew,
    /// Cancel the whole job.
    Cancel,
}

/// A [`ConflictAnswer`], optionally applied to every later conflict of
/// the same job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictResolution {
    pub answer: ConflictAnswer,
    pub apply_to_all: bool,
}

/// Answer to a [`JobEvent::Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorAnswer {
    /// Try the failed step again.
    Retry,
    /// Skip the item that failed.
    Skip,
    /// Skip this item and every later failing item without asking; each
    /// is recorded in [`JobReport::errors`].
    SkipAll,
    /// Stop the job, as if cancelled.
    Abort,
}

/// Stage of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// Queued, or counting the files and bytes to process.
    #[default]
    Scanning,
    /// Doing the work.
    Running,
}

/// Snapshot of a job's progress.
///
/// Files count every non-directory entry (regular files, symbolic links,
/// special files); bytes count regular-file contents. For trash jobs files
/// count the top-level items and bytes stay zero. `files_done` and
/// `bytes_done` count completed work only; skipped items are not included.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    pub phase: Phase,
    pub files_total: u64,
    pub files_done: u64,
    pub bytes_total: u64,
    pub bytes_done: u64,
    /// Source item being processed, if any.
    pub current: Option<PathBuf>,
}

/// Notification from a running job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    Progress {
        id: JobId,
        progress: Progress,
    },
    /// A destination file exists and the policy is [`ConflictPolicy::Ask`].
    /// The job waits for [`JobManager::answer_conflict`].
    Conflict {
        id: JobId,
        src: PathBuf,
        dest: PathBuf,
        src_size: u64,
        src_modified: Option<SystemTime>,
        dest_size: u64,
        dest_modified: Option<SystemTime>,
    },
    /// A step failed. The job waits for [`JobManager::answer_error`].
    Error {
        id: JobId,
        path: PathBuf,
        message: String,
    },
    /// The job ended; no further events follow for this id.
    Finished {
        id: JobId,
        report: JobReport,
    },
}

impl JobEvent {
    /// The job this event belongs to.
    pub fn id(&self) -> JobId {
        match self {
            JobEvent::Progress { id, .. }
            | JobEvent::Conflict { id, .. }
            | JobEvent::Error { id, .. }
            | JobEvent::Finished { id, .. } => *id,
        }
    }
}

/// Outcome of a finished job.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JobReport {
    /// Files (non-directory entries) completed.
    pub files_done: u64,
    /// Regular-file bytes completed.
    pub bytes_done: u64,
    /// Items left alone because of a skip answer or policy, an error that
    /// was skipped, or an unsupported special file. A skipped directory
    /// counts once.
    pub skipped: u64,
    /// Every failure that was not resolved by a successful retry, in
    /// order, including validation refusals and unsupported special files.
    pub errors: Vec<(PathBuf, String)>,
    /// The job was cancelled or aborted before completing.
    pub cancelled: bool,
    pub elapsed: Duration,
    /// For trash and move jobs, the steps that reverse what was done, in
    /// the order they were done: one per item moved by rename or moved
    /// whole across devices; where a directory was moved only in part
    /// across devices, one per file moved and per directory created. Trash
    /// jobs record nothing on macOS and Windows. For undo jobs, the steps of the batch
    /// that were not undone (refused, failed or cancelled), in order.
    pub undo: Vec<UndoOp>,
}

/// Short human-readable label for a job, e.g. `Copy 3 items → /x`.
pub fn describe(spec: &JobSpec) -> String {
    fn what(paths: &[PathBuf]) -> String {
        match paths {
            [one] => one
                .file_name()
                .unwrap_or(one.as_os_str())
                .to_string_lossy()
                .into_owned(),
            many => format!("{} items", many.len()),
        }
    }
    fn what_loc(locs: &[Location]) -> String {
        match locs {
            [one] => one.file_name().unwrap_or_default(),
            many => format!("{} items", many.len()),
        }
    }
    match spec {
        JobSpec::Copy { sources, dest } => {
            format!("Copy {} → {}", what(sources), dest.display())
        }
        JobSpec::Move { sources, dest } => {
            format!("Move {} → {}", what(sources), dest.display())
        }
        JobSpec::Delete { paths } => format!("Delete {}", what(paths)),
        JobSpec::Trash { paths } => format!("Trash {}", what(paths)),
        JobSpec::Undo { batch } => format!("Undo {}", batch.label),
        JobSpec::Extract { sources, dest, .. } => {
            let verb = if sources.first().is_some_and(|s| s.sftp().is_some()) {
                "Download"
            } else {
                "Extract"
            };
            format!("{verb} {} → {}", what_loc(sources), dest.display())
        }
        JobSpec::Upload { sources, dest, .. } => {
            format!("Upload {} → {dest}", what(sources))
        }
        JobSpec::RemoteDelete { paths, .. } => format!("Delete {}", what_loc(paths)),
        JobSpec::RemoteMkdir { dir, .. } => format!("Make folder {dir}"),
        JobSpec::RemoteRename { from, to, .. } => format!(
            "Rename {} → {}",
            from.file_name().unwrap_or_default(),
            to.file_name().unwrap_or_default()
        ),
        JobSpec::Pack { sources, dest, .. } => {
            format!("Archive {} → {}", what(sources), dest.display())
        }
    }
}
