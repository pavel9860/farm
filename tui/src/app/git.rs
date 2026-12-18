//! Git status of the panels' folders, computed on worker threads.
//!
//! Each panel's folder gets one `git status` run when it is entered and
//! again whenever the panel is refreshed (watcher events, Ctrl+R, after a
//! command or a job). Results are cached per folder, so going back shows
//! the last status at once while a fresh one runs. A run that times out
//! shows nothing, and the folder is left alone for a while.

use super::App;
use farm_core::git::{self, DirStatus};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Longest a `git status` run may take.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a folder whose run timed out is not tried again.
pub const SLOW_BACKOFF: Duration = Duration::from_secs(60);
/// Folders whose status is cached.
const CACHED_DIRS: usize = 32;

type Outcome = io::Result<Option<DirStatus>>;

struct Job {
    outcome: Receiver<Outcome>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Slot {
    dir: Option<PathBuf>,
    shown: Option<Arc<DirStatus>>,
    job: Option<Job>,
    again: bool,
}

/// Git state of both panels.
#[derive(Default)]
pub struct GitPanels {
    slots: [Slot; 2],
    cache: HashMap<PathBuf, Option<Arc<DirStatus>>>,
    order: VecDeque<PathBuf>,
    slow: HashMap<PathBuf, Instant>,
}

impl GitPanels {
    fn start(&mut self, i: usize, now: Instant) {
        let slot = &mut self.slots[i];
        slot.again = false;
        let Some(dir) = slot.dir.clone() else {
            slot.job = None;
            return;
        };
        if self.slow.get(&dir).is_some_and(|until| now < *until) {
            slot.job = None;
            return;
        }
        let (tx, outcome) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let spawned = std::thread::Builder::new()
            .name("farm-git".into())
            .spawn(move || {
                let _ = tx.send(git::run(&dir, GIT_TIMEOUT, &flag));
            });
        slot.job = spawned.ok().map(|_| Job { outcome, cancel });
    }

    /// Points panel `i` at `dir` (`None`: no git status for it). A new
    /// folder shows its cached status, if any, and starts a run.
    fn follow(&mut self, i: usize, dir: Option<&Path>, now: Instant) {
        if self.slots[i].dir.as_deref() == dir {
            return;
        }
        let slot = &mut self.slots[i];
        slot.job = None;
        slot.dir = dir.map(Path::to_path_buf);
        slot.shown = dir.and_then(|d| self.cache.get(d).cloned().flatten());
        self.start(i, now);
    }

    /// Runs git again for panel `i` (after the running run, if any).
    pub fn refresh(&mut self, i: usize) {
        let slot = &mut self.slots[i.min(1)];
        if slot.job.is_some() {
            slot.again = true;
        } else if let Some(dir) = &slot.dir {
            self.slow.remove(dir);
            self.start(i.min(1), Instant::now());
        }
    }

    fn remember(&mut self, dir: PathBuf, status: Option<Arc<DirStatus>>) {
        if self.cache.insert(dir.clone(), status).is_none() {
            self.order.push_back(dir);
        }
        while self.order.len() > CACHED_DIRS {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
            }
        }
    }

    /// Takes finished runs. Returns whether anything shown changed.
    fn poll(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for i in 0..2 {
            let Some(job) = &self.slots[i].job else {
                continue;
            };
            let outcome = match job.outcome.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("git worker stopped")),
            };
            self.slots[i].job = None;
            let Some(dir) = self.slots[i].dir.clone() else {
                continue;
            };
            let shown = match outcome {
                Ok(status) => {
                    let status = status.map(Arc::new);
                    self.remember(dir, status.clone());
                    status
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    if err.kind() == io::ErrorKind::TimedOut {
                        self.slow.insert(dir, now + SLOW_BACKOFF);
                    }
                    None
                }
            };
            if self.slots[i].shown != shown {
                self.slots[i].shown = shown;
                changed = true;
            }
            if self.slots[i].again {
                self.start(i, now);
            }
        }
        changed
    }

    /// Whether a run is in progress for panel `i`.
    pub fn running(&self, i: usize) -> bool {
        self.slots[i.min(1)].job.is_some()
    }
}

impl App {
    /// Git status of panel `i`'s folder, when it is inside a work tree and
    /// the status is known.
    pub fn git_status(&self, i: usize) -> Option<&DirStatus> {
        if !self.settings.config.panel.git_status {
            return None;
        }
        self.git.slots[i.min(1)].shown.as_deref()
    }

    /// Whether a git status run is in progress for panel `i`.
    pub fn git_running(&self, i: usize) -> bool {
        self.git.running(i)
    }

    /// Follows the panels' folders and takes finished runs.
    pub(super) fn poll_git(&mut self) {
        let now = self.now;
        let enabled = self.settings.config.panel.git_status;
        for i in 0..2 {
            let panel = &self.panels[i];
            let dir = (enabled && panel.list_title().is_none()).then(|| panel.cwd());
            self.git.follow(i, dir, now);
        }
        self.dirty |= self.git.poll(now);
    }
}
