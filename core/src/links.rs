//! Creating symbolic and hard links.

use crate::panel::normalize_lexically;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The kind of link to create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkKind {
    /// A symbolic link storing the target's path relative to the link.
    #[default]
    SymbolicRelative,
    /// A symbolic link storing the target's absolute path.
    SymbolicAbsolute,
    /// A hard link (files only, same filesystem).
    Hard,
}

/// The path that leads from directory `from_dir` to `to`, computed
/// lexically: both are normalized first (`.` and `..` resolved without
/// touching the disk). Returns `to` itself when they share no root (two
/// Windows drives), and `.` when they are equal.
pub fn relative_path(from_dir: &Path, to: &Path) -> PathBuf {
    let from = normalize_lexically(from_dir);
    let to = normalize_lexically(to);
    let (mut f, mut t) = (from.components().peekable(), to.components().peekable());
    let mut shared = 0;
    while let (Some(a), Some(b)) = (f.peek(), t.peek()) {
        if a != b {
            break;
        }
        f.next();
        t.next();
        shared += 1;
    }
    if shared == 0 && (from.has_root() || to.has_root()) {
        return to;
    }
    let mut out = PathBuf::new();
    for _ in f {
        out.push("..");
    }
    for c in t {
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// The text a symbolic link at `link` pointing to `target` stores for
/// `kind` (for [`LinkKind::Hard`], the absolute target). Relative paths
/// are computed between the real (symlink-resolved) parent directories,
/// so the link works however those directories were reached.
pub fn link_text(target: &Path, link: &Path, kind: LinkKind) -> io::Result<PathBuf> {
    let target = normalize_lexically(target);
    if kind != LinkKind::SymbolicRelative {
        return Ok(target);
    }
    let real_parent = |p: &Path| -> io::Result<PathBuf> {
        let name = p
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
        let parent = p.parent().unwrap_or(Path::new("."));
        Ok(fs::canonicalize(parent)?.join(name))
    };
    let target = real_parent(&target)?;
    let link = real_parent(&normalize_lexically(link))?;
    let link_dir = link.parent().unwrap_or(Path::new("."));
    Ok(relative_path(link_dir, &target))
}

/// Creates a link at `link` pointing to `target`. Never replaces an
/// existing `link` ([`io::ErrorKind::AlreadyExists`]); a hard link to a
/// directory is refused with [`io::ErrorKind::InvalidInput`].
pub fn create_link(target: &Path, link: &Path, kind: LinkKind) -> io::Result<()> {
    let target_meta = fs::symlink_metadata(target)?;
    if kind == LinkKind::Hard {
        if target_meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "directories cannot be hard-linked",
            ));
        }
        return fs::hard_link(target, link);
    }
    let text = link_text(target, link, kind)?;
    symlink(&text, link, fs::metadata(target).is_ok_and(|m| m.is_dir()))
}

#[cfg(unix)]
fn symlink(text: &Path, link: &Path, _is_dir: bool) -> io::Result<()> {
    std::os::unix::fs::symlink(text, link)
}

#[cfg(windows)]
fn symlink(text: &Path, link: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        std::os::windows::fs::symlink_dir(text, link)
    } else {
        std::os::windows::fs::symlink_file(text, link)
    }
}

#[cfg(not(any(unix, windows)))]
fn symlink(_: &Path, _: &Path, _: bool) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symbolic links are not supported on this platform",
    ))
}
