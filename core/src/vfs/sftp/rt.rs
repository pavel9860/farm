//! The async runtime behind the synchronous SFTP API: one small tokio
//! current-thread runtime on a dedicated thread, shared by every
//! connection. Callers hand it a future and wait for the result on their
//! own thread, with a timeout and a cancel flag.

use crate::vfs::cancelled_error;
use std::future::Future;
use std::io;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;
use tokio::runtime::Handle;

/// How often a waiting caller looks at its cancel flag.
const POLL: Duration = Duration::from_millis(25);

static HANDLE: OnceLock<io::Result<Handle>> = OnceLock::new();

/// The shared runtime, started on first use.
fn handle() -> io::Result<&'static Handle> {
    HANDLE
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("farm-ssh".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_io()
                        .enable_time()
                        .build();
                    match rt {
                        Ok(rt) => {
                            let _ = tx.send(Ok(rt.handle().clone()));
                            rt.block_on(std::future::pending::<()>());
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                        }
                    }
                })?;
            rx.recv()
                .unwrap_or_else(|_| Err(io::Error::other("the SSH runtime did not start")))
        })
        .as_ref()
        .map_err(|e| io::Error::new(e.kind(), e.to_string()))
}

/// The error for an operation that took longer than `limit`.
pub(crate) fn timeout_error(what: &str, limit: Duration) -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!("{what} timed out after {} s", limit.as_secs().max(1)),
    )
}

/// Runs `fut` on the runtime and waits for it on this thread. Fails with
/// a [`timeout_error`] after `limit` and with a cancelled error as soon as
/// `cancel` is set; the future is dropped in both cases.
pub(crate) fn call<T, F>(what: &str, fut: F, limit: Duration, cancel: &AtomicBool) -> io::Result<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled_error());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let task = handle()?.spawn(async move {
        let out = tokio::time::timeout(limit, fut).await;
        let _ = tx.send(out.ok());
    });
    loop {
        match rx.recv_timeout(POLL) {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => return Err(timeout_error(what, limit)),
            Err(RecvTimeoutError::Timeout) => {
                if cancel.load(Ordering::Relaxed) {
                    task.abort();
                    return Err(cancelled_error());
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other(format!("{what}: the SSH runtime stopped")));
            }
        }
    }
}

/// Spawns `fut` on the runtime without waiting for it.
pub(crate) fn spawn_detached<F>(fut: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    if let Ok(h) = handle() {
        h.spawn(fut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::is_cancelled;
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn calls_return_values_time_out_and_cancel() {
        let never = AtomicBool::new(false);
        assert_eq!(
            call("x", async { 7 }, Duration::from_secs(5), &never).unwrap(),
            7
        );
        let err = call(
            "sleep",
            async { tokio::time::sleep(Duration::from_secs(30)).await },
            Duration::from_millis(100),
            &never,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        let flag = Arc::new(AtomicBool::new(false));
        let f2 = Arc::clone(&flag);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            f2.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        let err = call(
            "sleep",
            async { tokio::time::sleep(Duration::from_secs(30)).await },
            Duration::from_secs(30),
            &flag,
        )
        .unwrap_err();
        assert!(is_cancelled(&err));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
