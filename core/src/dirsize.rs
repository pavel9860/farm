//! Recursive directory sizes, computed on a worker thread and cached.
//!
//! [`DirSizer::request`] queues a directory; one worker thread walks the
//! queued directories in order, iteratively and without following symbolic
//! links, and [`DirSizer::poll`] collects the results into a cache keyed by
//! path and checked against the directory's modification time. A file with
//! several hard links inside one walk is counted once. [`DirSizer::cancel`]
//! drops everything queued and stops the walk in progress.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;

/// Totals below one directory, not counting the directory itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DirSize {
    /// Bytes of regular-file contents.
    pub bytes: u64,
    /// Non-directory entries (files, symbolic links, special files).
    pub files: u64,
    /// Subdirectories at any depth.
    pub dirs: u64,
    /// Entries or directories that could not be read and are left out.
    pub unreadable: u64,
}

/// A size measured for a directory whose modification time was `mtime`.
#[derive(Debug, Clone, Copy)]
struct Cached {
    mtime: Option<SystemTime>,
    size: DirSize,
}

/// A queued directory and the generation it was queued in.
struct Job {
    dir: PathBuf,
    generation: u64,
}

/// A finished walk; `None` if it was cancelled.
struct Done {
    dir: PathBuf,
    generation: u64,
    outcome: Option<io::Result<Cached>>,
}

/// Owns the worker thread, the queue and the cache.
///
/// Dropping the sizer stops the walk in progress.
pub struct DirSizer {
    jobs: Option<Sender<Job>>,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    /// Bumped by [`cancel`](Self::cancel); walks of older generations stop.
    generation: Arc<AtomicU64>,
    pending: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Cached>,
}

impl Default for DirSizer {
    fn default() -> Self {
        DirSizer::new()
    }
}

impl DirSizer {
    /// A sizer with an empty cache. The worker starts on the first request.
    pub fn new() -> DirSizer {
        let (done_tx, done_rx) = mpsc::channel();
        DirSizer {
            jobs: None,
            done_tx,
            done_rx,
            generation: Arc::new(AtomicU64::new(0)),
            pending: HashSet::new(),
            cache: HashMap::new(),
        }
    }

    /// Queues `dir` unless it is already queued. A cached size is replaced
    /// when the walk finishes.
    pub fn request(&mut self, dir: &Path) {
        if !self.pending.insert(dir.to_path_buf()) {
            return;
        }
        let job = Job {
            dir: dir.to_path_buf(),
            generation: self.generation.load(Ordering::Relaxed),
        };
        let sent = match &self.jobs {
            Some(jobs) => jobs.send(job),
            None => Err(mpsc::SendError(job)),
        };
        if let Err(mpsc::SendError(job)) = sent {
            self.jobs = None;
            match self.spawn_worker() {
                Ok(jobs) => {
                    // A fresh channel's receiver is alive in the new thread.
                    let _ = jobs.send(job);
                    self.jobs = Some(jobs);
                }
                Err(err) => {
                    let _ = self.done_tx.send(Done {
                        dir: job.dir,
                        generation: job.generation,
                        outcome: Some(Err(err)),
                    });
                }
            }
        }
    }

    fn spawn_worker(&self) -> io::Result<Sender<Job>> {
        let (tx, rx) = mpsc::channel::<Job>();
        let done = self.done_tx.clone();
        let generation = Arc::clone(&self.generation);
        thread::Builder::new()
            .name("farm-dirsize".into())
            .spawn(move || {
                for job in rx {
                    let stale = || generation.load(Ordering::Relaxed) != job.generation;
                    let outcome = if stale() {
                        None
                    } else {
                        measure(&job.dir, &stale).transpose()
                    };
                    let finished = Done {
                        dir: job.dir,
                        generation: job.generation,
                        outcome,
                    };
                    if done.send(finished).is_err() {
                        return;
                    }
                }
            })?;
        Ok(tx)
    }

    /// Collects finished walks into the cache and returns them. Results of
    /// cancelled walks and errors are returned but not cached.
    pub fn poll(&mut self) -> Vec<(PathBuf, io::Result<DirSize>)> {
        let current = self.generation.load(Ordering::Relaxed);
        let mut out = Vec::new();
        while let Ok(done) = self.done_rx.try_recv() {
            if done.generation != current {
                continue;
            }
            self.pending.remove(&done.dir);
            match done.outcome {
                Some(Ok(cached)) => {
                    self.cache.insert(done.dir.clone(), cached);
                    out.push((done.dir, Ok(cached.size)));
                }
                Some(Err(err)) => out.push((done.dir, Err(err))),
                None => {}
            }
        }
        out
    }

    /// The cached size of `dir`, if it was measured while the directory's
    /// modification time was `mtime`.
    pub fn get(&self, dir: &Path, mtime: Option<SystemTime>) -> Option<DirSize> {
        self.cache
            .get(dir)
            .filter(|c| c.mtime == mtime)
            .map(|c| c.size)
    }

    /// Whether `dir` is queued or being measured.
    pub fn is_pending(&self, dir: &Path) -> bool {
        self.pending.contains(dir)
    }

    /// Whether any directory is queued or being measured.
    pub fn is_busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Drops every queued directory and stops the walk in progress.
    pub fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.pending.clear();
    }

    /// Forgets the sizes that a change directly inside `dir` makes stale:
    /// those of `dir` and of every directory above it.
    pub fn invalidate(&mut self, dir: &Path) {
        for ancestor in dir.ancestors() {
            self.cache.remove(ancestor);
        }
    }

    /// Forgets every cached size.
    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

impl Drop for DirSizer {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Walks `root`; `Ok(None)` if `stop` became true.
fn measure(root: &Path, stop: &dyn Fn() -> bool) -> io::Result<Option<Cached>> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a directory", root.display()),
        ));
    }
    let mut size = DirSize::default();
    let mut links = HardLinks::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if stop() {
            return Ok(None);
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            size.unreadable += 1;
            continue;
        };
        for entry in entries {
            if stop() {
                return Ok(None);
            }
            let Ok((path, meta)) = entry.and_then(|e| Ok((e.path(), e.metadata()?))) else {
                size.unreadable += 1;
                continue;
            };
            if meta.is_dir() {
                size.dirs += 1;
                stack.push(path);
            } else if links.first_sight(&meta) {
                size.files += 1;
                if meta.is_file() {
                    size.bytes += meta.len();
                }
            }
        }
    }
    Ok(Some(Cached {
        mtime: meta.modified().ok(),
        size,
    }))
}

/// Remembers files with more than one hard link so each counts once.
#[derive(Default)]
struct HardLinks {
    #[cfg(unix)]
    seen: HashSet<(u64, u64)>,
}

impl HardLinks {
    #[cfg(unix)]
    fn first_sight(&mut self, meta: &fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() < 2 || self.seen.insert((meta.dev(), meta.ino()))
    }

    #[cfg(not(unix))]
    fn first_sight(&mut self, _: &fs::Metadata) -> bool {
        true
    }
}
