//! Viewer search on a worker thread.

use super::search::Needle;
use super::{Direction, FileViewer, SearchHit, SearchQuery};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// Outcome of a search: the hit, `None` when nothing matched, or the error
/// (`ErrorKind::Interrupted` after [`SearchTask::cancel`]).
pub type SearchOutcome = io::Result<Option<SearchHit>>;

/// A search running on its own thread over its own handle to the viewed
/// file, started by [`FileViewer::search_task`]. Dropping the task cancels
/// the search.
pub struct SearchTask {
    outcome: Receiver<SearchOutcome>,
    cancel: Arc<AtomicBool>,
    scanned: Arc<AtomicU64>,
    total: u64,
    finished: bool,
}

impl FileViewer {
    /// Starts the search [`search`](Self::search) would do, on a worker
    /// thread, and returns at once. The viewer is not changed: pass the
    /// hit to [`apply_hit`](Self::apply_hit). The search sees the file as
    /// of now; a later [`reload`](Self::reload) does not affect it.
    pub fn search_task(&self, query: &SearchQuery, direction: Direction) -> io::Result<SearchTask> {
        let (tx, outcome) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let scanned = Arc::new(AtomicU64::new(0));
        let total = self.src.len();
        let mut task = SearchTask {
            outcome,
            cancel: Arc::clone(&cancel),
            scanned: Arc::clone(&scanned),
            total,
            finished: false,
        };
        let Some(needle) = Needle::new(query, self.fmt) else {
            // An empty query finds nothing; the receiver gets the answer
            // without a thread.
            let _ = tx.send(Ok(None));
            return Ok(task);
        };
        let start = self.search_start(&needle, direction);
        let mut src = self.src.try_clone()?;
        let spawned = thread::Builder::new()
            .name("farm-viewer-search".into())
            .spawn(move || {
                let outcome = needle.search(&mut src, start, direction, &cancel, &scanned);
                // The task may have been dropped; nobody wants the answer.
                let _ = tx.send(outcome);
            });
        if let Err(err) = spawned {
            task.finished = true;
            return Err(err);
        }
        Ok(task)
    }
}

impl SearchTask {
    /// The outcome, once: `None` while the search runs (and after the
    /// outcome was returned).
    pub fn poll(&mut self) -> Option<SearchOutcome> {
        if self.finished {
            return None;
        }
        match self.outcome.try_recv() {
            Ok(outcome) => {
                self.finished = true;
                Some(outcome)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.finished = true;
                Some(Err(io::Error::other("the search thread stopped")))
            }
        }
    }

    /// Asks the search to stop; it ends within one window of
    /// [`SEARCH_CHUNK`](super::SEARCH_CHUNK) candidates with
    /// `ErrorKind::Interrupted`.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether the outcome has been returned by [`poll`](Self::poll).
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Share of the file examined so far, from 0.0 to 1.0.
    pub fn progress(&self) -> f64 {
        if self.total == 0 {
            return 1.0;
        }
        let scanned = self.scanned.load(Ordering::Relaxed).min(self.total);
        scanned as f64 / self.total as f64
    }
}

impl Drop for SearchTask {
    fn drop(&mut self) {
        self.cancel();
    }
}
