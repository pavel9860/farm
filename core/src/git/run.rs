//! Running `git status` with a timeout, a cancel flag and an output cap.

use super::{DirStatus, parse};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Largest `git status` output read; a bigger report counts as a failure.
pub const MAX_OUTPUT: usize = 64 << 20;

/// How often the child is checked for exit, timeout and cancellation.
const POLL: Duration = Duration::from_millis(5);

/// Settings that keep git from running programs named in a repository's
/// own config, and from writing to it.
const SAFE: &[&str] = &["-c", "core.fsmonitor=false", "--no-optional-locks"];

/// The git status of the entries of `dir`, or `Ok(None)` when `dir` is not
/// inside a git work tree or git is not installed. Gives up (with
/// `ErrorKind::TimedOut`) after `timeout` and (with
/// `ErrorKind::Interrupted`) as soon as `cancel` is set, killing git.
pub fn run(dir: &Path, timeout: Duration, cancel: &AtomicBool) -> io::Result<Option<DirStatus>> {
    let deadline = Instant::now() + timeout;
    let mut probe = git(dir);
    probe.args(["rev-parse", "--is-inside-work-tree", "--show-prefix"]);
    let out = match capture(probe, deadline, cancel) {
        Ok(Some(out)) => out,
        Ok(None) => return Ok(None),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let text = String::from_utf8_lossy(&out);
    let mut lines = text.lines();
    if lines.next() != Some("true") {
        return Ok(None);
    }
    let prefix = lines.next().unwrap_or_default().as_bytes().to_vec();
    let mut status = git(dir);
    for key in repo_filter_commands(dir, deadline, cancel)? {
        status.arg("-c").arg(format!("{key}="));
    }
    status.args([
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--untracked-files=normal",
        "--ignored=matching",
        "--ignore-submodules=dirty",
        "--",
        ".",
    ]);
    let Some(out) = capture(status, deadline, cancel)? else {
        return Ok(None);
    };
    let report = parse(&out).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.0))?;
    Ok(Some(DirStatus::from_report(&report, &prefix)))
}

/// The unified diff of `file` against `HEAD` (staged and unstaged changes
/// together), or `Ok(None)` when `file` is not in a git work tree, git is
/// missing or the file has no commit to compare with. External diff
/// programs and text conversion filters named in the repository are not
/// run. Gives up like [`run`].
pub fn diff(file: &Path, timeout: Duration, cancel: &AtomicBool) -> io::Result<Option<String>> {
    let deadline = Instant::now() + timeout;
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return Ok(None);
    };
    let mut cmd = git(dir);
    for key in repo_filter_commands(dir, deadline, cancel)? {
        cmd.arg("-c").arg(format!("{key}="));
    }
    cmd.args([
        "diff",
        "HEAD",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--",
    ]);
    cmd.arg(name);
    match capture(cmd, deadline, cancel) {
        Ok(Some(out)) => Ok(Some(String::from_utf8_lossy(&out).into_owned())),
        Ok(None) => Ok(None),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// The `filter.<driver>.clean` and `filter.<driver>.process` keys set by
/// the repository's own config: `.git/config`, the per-worktree
/// `config.worktree`, and files they include. `git status` may run these
/// commands to re-hash a file whose stat data changed, so a repository
/// someone else made could run any program just by being browsed. The
/// caller blanks each one, which git treats as "no filter"; drivers only
/// in the user's global and system config (git-lfs) still run.
///
/// Submodules have configs of their own that are not read here; the
/// caller keeps git from running `git status` inside them
/// (`--ignore-submodules=dirty`).
fn repo_filter_commands(
    dir: &Path,
    deadline: Instant,
    cancel: &AtomicBool,
) -> io::Result<Vec<String>> {
    const KEYS: &str = r"^filter\..*\.(clean|process)$";
    let mut cmd = git(dir);
    cmd.args([
        "config",
        "-z",
        "--includes",
        "--show-scope",
        "--get-regexp",
        KEYS,
    ]);
    if let Some(out) = capture_config(cmd, deadline, cancel)? {
        return Ok(repo_scoped_keys(&out));
    }
    // git before 2.26 has no --show-scope: ask each repository scope.
    let mut keys = Vec::new();
    for scope in ["--local", "--worktree"] {
        let mut cmd = git(dir);
        cmd.args(["config", "-z", scope, "--includes", "--get-regexp", KEYS]);
        if let Some(out) = capture_config(cmd, deadline, cancel)? {
            keys.extend(filter_keys(&out));
        }
    }
    keys.sort();
    keys.dedup();
    Ok(keys)
}

/// Runs `git config --get-regexp`: its output, an empty one when nothing
/// matched (exit status 1), `None` when git refused the command.
fn capture_config(
    cmd: Command,
    deadline: Instant,
    cancel: &AtomicBool,
) -> io::Result<Option<Vec<u8>>> {
    Ok(match capture_status(cmd, deadline, cancel)? {
        (out, Some(0)) => Some(out),
        (_, Some(1)) => Some(Vec::new()),
        _ => None,
    })
}

/// Keys from `git config -z --get-regexp` output: records end in NUL and
/// the key ends at the first newline of a record.
fn filter_keys(out: &[u8]) -> Vec<String> {
    let mut keys: Vec<String> = out.split(|b| *b == 0).filter_map(record_key).collect();
    keys.sort();
    keys.dedup();
    keys
}

fn record_key(rec: &[u8]) -> Option<String> {
    let key = rec.split(|b| *b == b'\n').next()?;
    let key = std::str::from_utf8(key).ok()?;
    (!key.is_empty()).then(|| key.to_owned())
}

/// Keys from `git config -z --show-scope --get-regexp` output (a scope
/// record, then a key record, each ending in NUL) whose scope is the
/// repository's own (`local` or `worktree`).
fn repo_scoped_keys(out: &[u8]) -> Vec<String> {
    let mut records = out.split(|b| *b == 0);
    let mut keys = Vec::new();
    while let (Some(scope), Some(rec)) = (records.next(), records.next()) {
        if matches!(scope, b"local" | b"worktree")
            && let Some(key) = record_key(rec)
        {
            keys.push(key);
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(SAFE)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

/// Runs `cmd`, returning its stdout if it exits successfully, `None` if it
/// fails.
fn capture(cmd: Command, deadline: Instant, cancel: &AtomicBool) -> io::Result<Option<Vec<u8>>> {
    let (out, code) = capture_status(cmd, deadline, cancel)?;
    Ok((code == Some(0)).then_some(out))
}

/// Runs `cmd`, returning its stdout and exit code (`None` when killed by a
/// signal).
fn capture_status(
    mut cmd: Command,
    deadline: Instant,
    cancel: &AtomicBool,
) -> io::Result<(Vec<u8>, Option<i32>)> {
    let mut child = cmd.spawn()?;
    let Some(mut stdout) = child.stdout.take() else {
        kill(&mut child);
        return Err(io::Error::other("no pipe to git"));
    };
    let overflow = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&overflow);
    let reader = std::thread::Builder::new()
        .name("farm-git-read".into())
        .spawn(move || {
            let mut buf = Vec::new();
            let result = (&mut stdout)
                .take(MAX_OUTPUT as u64 + 1)
                .read_to_end(&mut buf);
            if buf.len() > MAX_OUTPUT {
                flag.store(true, Ordering::Relaxed);
            }
            result.map(|_| buf)
        });
    let reader = match reader {
        Ok(r) => r,
        Err(err) => {
            kill(&mut child);
            return Err(err);
        }
    };
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let stop = if cancel.load(Ordering::Relaxed) {
            Some(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
        } else if overflow.load(Ordering::Relaxed) {
            Some(io::Error::other("git status output too large"))
        } else if Instant::now() >= deadline {
            Some(io::Error::new(
                io::ErrorKind::TimedOut,
                "git status timed out",
            ))
        } else {
            None
        };
        if let Some(err) = stop {
            kill(&mut child);
            let _ = reader.join();
            return Err(err);
        }
        std::thread::sleep(POLL);
    };
    let out = reader
        .join()
        .map_err(|_| io::Error::other("git reader failed"))??;
    if overflow.load(Ordering::Relaxed) {
        return Err(io::Error::other("git status output too large"));
    }
    Ok((out, status.code()))
}

fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::{filter_keys, repo_scoped_keys};

    #[test]
    fn scoped_keys_keep_the_repository_scopes() {
        let out = b"system\0filter.lfs.clean\ngit-lfs clean\0local\0filter.a.clean\nx\0\
                    worktree\0filter.b.process\ny\nz\0global\0filter.c.clean\nq\0\
                    command\0filter.d.clean\nr\0";
        assert_eq!(
            repo_scoped_keys(out),
            vec!["filter.a.clean".to_owned(), "filter.b.process".to_owned()]
        );
        assert!(repo_scoped_keys(b"").is_empty());
    }

    #[test]
    fn filter_keys_take_the_key_of_each_record() {
        let out =
            b"filter.evil.clean\nsh -c 'x'\0filter.Odd Name.process\na\nb\0filter.evil.clean\ny\0";
        assert_eq!(
            filter_keys(out),
            vec![
                "filter.Odd Name.process".to_owned(),
                "filter.evil.clean".to_owned()
            ]
        );
        assert!(filter_keys(b"").is_empty());
    }
}
