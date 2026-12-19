//! A worker thread with a cancel flag, progress reports and one result,
//! polled from the UI thread.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

enum Message<P, T> {
    Progress(P),
    Done(T),
}

/// What [`Task::poll`] found.
#[derive(Debug)]
pub enum Polled<P, T> {
    /// Still running; the latest progress reported since the last poll.
    Running(Option<P>),
    /// Finished with this result.
    Done(T),
    /// The worker died without a result.
    Lost,
}

/// Background work started by [`Task::spawn`]. Dropping it cancels the
/// work (the thread notices at its next cancel check).
pub struct Task<P, T> {
    rx: Receiver<Message<P, T>>,
    cancel: Arc<AtomicBool>,
}

impl<P: Send + 'static, T: Send + 'static> Task<P, T> {
    /// Runs `work` on a new thread. It gets the cancel flag and a function
    /// to report progress with.
    pub fn spawn(
        name: &str,
        work: impl FnOnce(&AtomicBool, &mut dyn FnMut(P)) -> T + Send + 'static,
    ) -> io::Result<Task<P, T>> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        thread::Builder::new()
            .name(format!("farm-{name}"))
            .spawn(move || {
                let progress_tx = tx.clone();
                let mut progress = |p| {
                    let _ = progress_tx.send(Message::Progress(p));
                };
                let result = work(&flag, &mut progress);
                let _ = tx.send(Message::Done(result));
            })?;
        Ok(Task { rx, cancel })
    }
}

impl<T: Send + 'static> Task<(), T> {
    /// Runs `work` on a new thread; no progress, cancel is not observed.
    pub fn once(name: &str, work: impl FnOnce() -> T + Send + 'static) -> io::Result<Task<(), T>> {
        Task::spawn(name, move |_, _| work())
    }
}

impl<P, T> Task<P, T> {
    /// Drains what the worker sent.
    pub fn poll(&self) -> Polled<P, T> {
        let mut latest = None;
        loop {
            match self.rx.try_recv() {
                Ok(Message::Progress(p)) => latest = Some(p),
                Ok(Message::Done(result)) => return Polled::Done(result),
                Err(TryRecvError::Empty) => return Polled::Running(latest),
                Err(TryRecvError::Disconnected) => return Polled::Lost,
            }
        }
    }

    /// Asks the worker to stop.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl<P, T> Drop for Task<P, T> {
    fn drop(&mut self) {
        self.cancel();
    }
}
