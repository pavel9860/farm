//! Persistent state files (bookmarks, frecency, folder history): where
//! they live, how they are written, and the escaping used by the
//! line-based formats.
//!
//! Writes are atomic: the new content goes to a temporary file in the
//! same directory, is flushed to disk and then renamed over the target,
//! so a crash leaves either the old or the new file, never a torn one.
//! [`StateWriter`] does this on a background thread so the UI never waits
//! for the disk.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

/// The platform's per-user data directory for farm, read from the
/// environment through `env`: `$XDG_DATA_HOME/farm` or
/// `~/.local/share/farm` on Unix, `~/Library/Application Support/farm`
/// on macOS, `%LOCALAPPDATA%\farm` on Windows. `None` when the variables
/// it needs are unset or not absolute.
pub fn data_dir_from(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| env(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        absolute("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        absolute("HOME")?
            .join("Library")
            .join("Application Support")
    } else {
        match absolute("XDG_DATA_HOME") {
            Some(dir) => dir,
            None => absolute("HOME")?.join(".local").join("share"),
        }
    };
    Some(base.join("farm"))
}

/// [`data_dir_from`] over the process environment.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_from(|name| std::env::var_os(name))
}

/// Reads a state file. A missing file is `Ok(None)`; any other failure,
/// including content that is not UTF-8, is an error the caller reports
/// as a warning.
pub fn read_text(path: &Path) -> io::Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not valid UTF-8")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Replaces `path` with `bytes` atomically, creating its directory if
/// needed. The temporary file is removed again if anything fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_with(path, bytes, None)
}

/// Like [`write_atomic`], but the temporary file gets `perms` before it is
/// renamed into place, so the contents are never readable more widely than
/// the original file.
pub fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    perms: Option<fs::Permissions>,
) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    fs::create_dir_all(dir)?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = dir.join(tmp_name);
    let result = File::create_new(&tmp)
        .and_then(|mut file| {
            if let Some(p) = perms {
                file.set_permissions(p)?;
            }
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Encodes a path as one line of text: `\` becomes `\\`, tab, newline
/// and carriage return become `\t`, `\n`, `\r`, other ASCII control
/// characters and bytes that are not UTF-8 become `\xHH`. `None` for a
/// path the platform cannot represent portably (non-Unicode on Windows).
pub fn escape_path(path: &Path) -> Option<String> {
    let bytes = path_bytes(path)?;
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\t' => out.push_str("\\t"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                c if c.is_ascii_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
                c => out.push(c),
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    Some(out)
}

/// Decodes [`escape_path`]'s output. `None` for malformed escapes or, on
/// Windows, bytes that are not UTF-8.
pub fn unescape_path(text: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next()? {
            '\\' => bytes.push(b'\\'),
            't' => bytes.push(b'\t'),
            'n' => bytes.push(b'\n'),
            'r' => bytes.push(b'\r'),
            'x' => {
                let hi = chars.next()?.to_digit(16)?;
                let lo = chars.next()?.to_digit(16)?;
                bytes.push((hi * 16 + lo) as u8);
            }
            _ => return None,
        }
    }
    path_from_bytes(bytes)
}

/// The exact bytes of `path` where the platform allows it.
#[cfg(unix)]
pub(crate) fn path_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(path.as_os_str().as_bytes().to_vec())
}

/// The exact bytes of `path` where the platform allows it.
#[cfg(not(unix))]
pub(crate) fn path_bytes(path: &Path) -> Option<Vec<u8>> {
    path.to_str().map(|s| s.as_bytes().to_vec())
}

/// The inverse of [`path_bytes`].
#[cfg(unix)]
pub(crate) fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// The inverse of [`path_bytes`].
#[cfg(not(unix))]
pub(crate) fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

/// Writes state files on a background thread. Requests for the same path
/// that pile up are coalesced: only the newest content is written.
/// Dropping the writer finishes the outstanding writes before returning.
pub struct StateWriter {
    tx: Option<Sender<(PathBuf, Vec<u8>)>>,
    errors: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl StateWriter {
    /// Starts the writer thread.
    pub fn new() -> io::Result<StateWriter> {
        let (tx, rx) = mpsc::channel::<(PathBuf, Vec<u8>)>();
        let (err_tx, errors) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("farm-state".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut pending: HashMap<PathBuf, Vec<u8>> = HashMap::new();
                    pending.insert(first.0, first.1);
                    pending.extend(rx.try_iter());
                    for (path, bytes) in pending {
                        if let Err(err) = write_atomic(&path, &bytes) {
                            let _ = err_tx.send(format!("Cannot save {}: {err}", path.display()));
                        }
                    }
                }
            })?;
        Ok(StateWriter {
            tx: Some(tx),
            errors,
            thread: Some(thread),
        })
    }

    /// Queues `bytes` to replace `path`.
    pub fn save(&self, path: PathBuf, bytes: Vec<u8>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send((path, bytes));
        }
    }

    /// Messages of writes that failed since the last call.
    pub fn take_errors(&self) -> Vec<String> {
        self.errors.try_iter().collect()
    }
}

impl Drop for StateWriter {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_round_trips_awkward_names() {
        for raw in [
            "/plain/path",
            "/tab\there",
            "/new\nline",
            "/back\\slash",
            "/ünï/ç",
        ] {
            let escaped = escape_path(Path::new(raw)).unwrap();
            assert!(!escaped.contains(['\n', '\t', '\r']), "{escaped:?}");
            assert_eq!(unescape_path(&escaped).unwrap(), Path::new(raw));
        }
        assert_eq!(unescape_path("/bad\\q"), None);
        assert_eq!(unescape_path("/bad\\x4"), None);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_bytes_survive_escaping() {
        use std::os::unix::ffi::OsStrExt;
        let raw = Path::new(std::ffi::OsStr::from_bytes(b"/x/\xff\xfeend"));
        let escaped = escape_path(raw).unwrap();
        assert_eq!(escaped, "/x/\\xff\\xfeend");
        assert_eq!(unescape_path(&escaped).unwrap(), raw);
    }

    #[test]
    fn data_dir_follows_the_platform_variables() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        if cfg!(windows) {
            let dir = data_dir_from(env(&[("LOCALAPPDATA", r"C:\Users\u\AppData\Local")]));
            assert_eq!(dir, Some(PathBuf::from(r"C:\Users\u\AppData\Local\farm")));
        } else if cfg!(target_os = "macos") {
            let dir = data_dir_from(env(&[("HOME", "/Users/u")]));
            assert_eq!(
                dir,
                Some(PathBuf::from("/Users/u/Library/Application Support/farm"))
            );
        } else {
            let xdg = data_dir_from(env(&[("XDG_DATA_HOME", "/d"), ("HOME", "/h")]));
            assert_eq!(xdg, Some(PathBuf::from("/d/farm")));
            let home = data_dir_from(env(&[("XDG_DATA_HOME", "rel"), ("HOME", "/h")]));
            assert_eq!(home, Some(PathBuf::from("/h/.local/share/farm")));
            assert_eq!(data_dir_from(env(&[])), None);
        }
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sub").join("state.txt");
        write_atomic(&target, b"one").unwrap();
        write_atomic(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [OsString::from("state.txt")]);
    }

    #[test]
    fn writer_flushes_everything_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("s");
        {
            let writer = StateWriter::new().unwrap();
            for i in 0..50 {
                writer.save(target.clone(), format!("v{i}").into_bytes());
            }
        }
        assert_eq!(fs::read_to_string(&target).unwrap(), "v49");
    }

    #[test]
    fn missing_files_read_as_none_and_binary_as_error() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_text(&dir.path().join("absent")).unwrap(), None);
        fs::write(dir.path().join("bin"), [0xff, 0xfe]).unwrap();
        assert!(read_text(&dir.path().join("bin")).is_err());
    }
}
