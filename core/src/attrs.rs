//! File attributes: Unix permission bits, modification time and
//! ownership, read and applied without following symbolic links. On
//! Windows only the read-only flag (shown as the write bits) and the
//! modification time apply.
//!
//! Applying recursively walks a tree, so callers run [`apply`] on a
//! worker thread.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain

#[cfg(not(unix))]
use filetime::FileTime;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
#[cfg(not(unix))]
use std::sync::atomic::Ordering;
use std::time::SystemTime;

/// The twelve permission bits: setuid, setgid, sticky and rwx for user,
/// group and others.
pub const MODE_BITS: u32 = 0o7777;

/// Attributes of one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attrs {
    /// Permission bits (`mode & 0o7777`).
    pub mode: u32,
    /// Modification time of the entry itself.
    pub mtime: Option<SystemTime>,
    /// Owner user id (Unix).
    pub uid: Option<u32>,
    /// Owner group id (Unix).
    pub gid: Option<u32>,
    /// The entry is a symbolic link (its mode is not changed).
    pub is_symlink: bool,
    /// The entry is a directory (not a link to one).
    pub is_dir: bool,
}

/// Reads the attributes of `path` itself, not of a link's target.
pub fn read(path: &Path) -> io::Result<Attrs> {
    let meta = fs::symlink_metadata(path)?;
    Ok(attrs_of(&meta))
}

#[cfg(unix)]
fn attrs_of(meta: &Metadata) -> Attrs {
    use std::os::unix::fs::MetadataExt;
    Attrs {
        mode: meta.mode() & MODE_BITS,
        mtime: meta.modified().ok(),
        uid: Some(meta.uid()),
        gid: Some(meta.gid()),
        is_symlink: meta.file_type().is_symlink(),
        is_dir: meta.is_dir(),
    }
}

#[cfg(not(unix))]
fn attrs_of(meta: &Metadata) -> Attrs {
    Attrs {
        mode: if meta.permissions().readonly() {
            0o444
        } else {
            0o666
        },
        mtime: meta.modified().ok(),
        uid: None,
        gid: None,
        is_symlink: meta.file_type().is_symlink(),
        is_dir: meta.is_dir(),
    }
}

/// What to change; everything left `None` or zero stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttrChange {
    /// Permission bits to turn on.
    pub set: u32,
    /// Permission bits to turn off.
    pub clear: u32,
    /// New modification time.
    pub mtime: Option<SystemTime>,
    /// New owner user id (Unix).
    pub uid: Option<u32>,
    /// New owner group id (Unix).
    pub gid: Option<u32>,
}

impl AttrChange {
    /// Whether the change changes nothing.
    pub fn is_empty(&self) -> bool {
        (self.set | self.clear) & MODE_BITS == 0
            && self.mtime.is_none()
            && self.uid.is_none()
            && self.gid.is_none()
    }

    /// `mode` with the change's bits applied.
    pub fn apply_to_mode(&self, mode: u32) -> u32 {
        ((mode & !self.clear) | self.set) & MODE_BITS
    }
}

/// What [`apply`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttrReport {
    /// Entries processed without error.
    pub changed: u64,
    /// Entries that failed, with the error message.
    pub errors: Vec<(PathBuf, String)>,
}

/// Applies `change` to each of `paths` and, with `recursive`, to
/// everything inside directories among them. Symbolic links are never
/// followed or descended into; a link's own owner and time are changed
/// but not its mode. Per-entry failures are collected in the report;
/// fails only with [`io::ErrorKind::Interrupted`] once `cancel` is set.
pub fn apply(
    paths: &[PathBuf],
    change: &AttrChange,
    recursive: bool,
    cancel: &AtomicBool,
) -> io::Result<AttrReport> {
    #[cfg(unix)]
    {
        walk_at::apply(paths, change, recursive, cancel)
    }
    #[cfg(not(unix))]
    {
        apply_by_path(paths, change, recursive, cancel)
    }
}

/// [`apply`] by path, for platforms without directory-relative calls.
#[cfg(not(unix))]
fn apply_by_path(
    paths: &[PathBuf],
    change: &AttrChange,
    recursive: bool,
    cancel: &AtomicBool,
) -> io::Result<AttrReport> {
    let mut report = AttrReport::default();
    let mut stack: Vec<PathBuf> = paths.iter().rev().cloned().collect();
    while let Some(path) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                report.errors.push((path, e.to_string()));
                continue;
            }
        };
        let descend = recursive && meta.is_dir();
        // List first: the change may remove our permission to read it.
        let listed = descend.then(|| children(&path));
        match apply_one(&path, &meta, change) {
            Ok(()) => report.changed += 1,
            Err(e) => report.errors.push((path.clone(), e.to_string())),
        }
        let Some(listed) = listed else {
            continue;
        };
        match listed.or_else(|_| children(&path)) {
            Ok(mut kids) => {
                kids.reverse();
                stack.extend(kids);
            }
            Err(e) => report.errors.push((path, e.to_string())),
        }
    }
    Ok(report)
}

#[cfg(not(unix))]
fn children(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut kids: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<_>>()?;
    kids.sort();
    Ok(kids)
}

#[cfg(not(unix))]
fn apply_one(path: &Path, meta: &Metadata, change: &AttrChange) -> io::Result<()> {
    if !meta.file_type().is_symlink() {
        let mut perms = meta.permissions();
        if change.clear & 0o222 == 0o222 {
            perms.set_readonly(true);
        } else if change.set & 0o222 != 0 {
            // Off Unix this clears the read-only attribute; no mode bits exist.
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
        }
        if perms != meta.permissions() {
            fs::set_permissions(path, perms)?;
        }
    }
    set_mtime(path, meta, change)
}

#[cfg(not(unix))]
fn set_mtime(path: &Path, meta: &Metadata, change: &AttrChange) -> io::Result<()> {
    let Some(mtime) = change.mtime else {
        return Ok(());
    };
    let atime = FileTime::from_last_access_time(meta);
    filetime::set_symlink_file_times(path, atime, FileTime::from_system_time(mtime))
}

#[cfg(unix)]
mod names;
#[cfg(unix)]
mod walk_at;

#[cfg(unix)]
pub use names::{group_id, group_name, user_id, user_name};

/// A user id from a number or a user name.
#[cfg(not(unix))]
pub fn user_id(_: &str) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "ownership is not supported on this platform",
    ))
}

/// A group id from a number or a group name.
#[cfg(not(unix))]
pub fn group_id(_: &str) -> io::Result<u32> {
    user_id("")
}

/// The name of user `uid`, if known.
#[cfg(not(unix))]
pub fn user_name(_: u32) -> Option<String> {
    None
}

/// The name of group `gid`, if known.
#[cfg(not(unix))]
pub fn group_name(_: u32) -> Option<String> {
    None
}
