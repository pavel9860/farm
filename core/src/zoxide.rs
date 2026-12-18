//! Reading zoxide's database through its command-line interface, so its
//! directories can be merged into farm's own jump candidates.

use crate::frecency::parse_zoxide_scores;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Runs `zoxide query --list --score` and parses its output. Fails if the
/// binary is missing, exits unsuccessfully, or doesn't finish within
/// `timeout` (it is then killed). Blocks: call it from a worker thread.
pub fn query_scores(timeout: Duration) -> io::Result<Vec<(PathBuf, f64)>> {
    let mut child = Command::new("zoxide")
        .args(["query", "--list", "--score"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no stdout"))?;
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("farm-zoxide".into())
        .spawn(move || {
            let mut out = Vec::new();
            let result = stdout.read_to_end(&mut out).map(|_| out);
            let _ = tx.send(result);
        })?;
    let output = match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "zoxide timed out"));
        }
    };
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!("zoxide exited with {status}")));
    }
    Ok(parse_zoxide_scores(&output?))
}
