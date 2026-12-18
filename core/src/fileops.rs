//! Small synchronous filesystem helpers that touch only metadata and are
//! cheap enough to call on the UI thread. Anything that copies data or
//! walks a tree belongs to [`crate::jobs`].

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Creates `path` and any missing parents, and returns the directories
/// it created, outermost first (`path` itself last). Fails with
/// [`io::ErrorKind::AlreadyExists`] if `path` itself already exists.
pub fn make_dir(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing: Vec<&Path> = Vec::new();
    for dir in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(dir),
            _ => break,
        }
    }
    if missing.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", path.display()),
        ));
    }
    let mut created = Vec::with_capacity(missing.len());
    for dir in missing.into_iter().rev() {
        match fs::create_dir(dir) {
            Ok(()) => created.push(dir.to_path_buf()),
            // Someone else made a parent meanwhile; only `path` must be new.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir != path => {}
            Err(e) => return Err(e),
        }
    }
    Ok(created)
}

/// Renames `old` to `new_name` within the same directory and returns the
/// new path.
///
/// `new_name` must be a single file name: empty, `.`, `..` and names
/// containing a path separator are rejected with
/// [`io::ErrorKind::InvalidInput`]. An existing entry named `new_name` is
/// never replaced ([`io::ErrorKind::AlreadyExists`]), except that a rename
/// that differs only in case (or Unicode normalization) on a filesystem
/// that folds them is carried out through a temporary name.
pub fn rename_entry(old: &Path, new_name: &OsStr) -> io::Result<PathBuf> {
    validate_name(new_name)?;
    let old_name = old
        .file_name()
        .ok_or_else(|| invalid("the entry to rename has no file name"))?;
    let dir = match old.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let new = old.with_file_name(new_name);
    let old_meta = fs::symlink_metadata(old)?;
    if old_name == new_name {
        return Ok(new);
    }
    match fs::symlink_metadata(&new) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match rename_noreplace(old, &new) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "an entry with that name already exists",
            )),
            Err(e) => Err(e),
            Ok(()) => Ok(new),
        },
        Err(e) => Err(e),
        Ok(new_meta) => {
            if !is_folded_alias(dir, old_name, &old_meta, new_name, &new_meta)? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "an entry with that name already exists",
                ));
            }
            let tmp = free_numbered_path(dir, OsStr::new(".farm-rename"))?;
            rename_noreplace(old, &tmp)?;
            if let Err(e) = fs::rename(&tmp, &new) {
                let _ = fs::rename(&tmp, old);
                return Err(e);
            }
            Ok(new)
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn validate_name(name: &OsStr) -> io::Result<()> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(invalid("not a valid file name"));
    }
    let has_separator = name
        .as_encoded_bytes()
        .iter()
        .any(|&b| std::path::is_separator(char::from(b)));
    if has_separator {
        return Err(invalid("a file name cannot contain a path separator"));
    }
    Ok(())
}

/// True if looking up `new_name` found the entry `old_name` itself, which
/// happens on case-insensitive or normalizing filesystems. A different
/// entry (including another hard link to the same file) is not an alias.
fn is_folded_alias(
    dir: &Path,
    old_name: &OsStr,
    old_meta: &fs::Metadata,
    new_name: &OsStr,
    new_meta: &fs::Metadata,
) -> io::Result<bool> {
    if !same_entry_identity(old_name, old_meta, new_name, new_meta) {
        return Ok(false);
    }
    for entry in fs::read_dir(dir)? {
        if entry?.file_name() == new_name {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(unix)]
fn same_entry_identity(_: &OsStr, a: &fs::Metadata, _: &OsStr, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_entry_identity(a: &OsStr, _: &fs::Metadata, b: &OsStr, _: &fs::Metadata) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Longest file name, in bytes, accepted by common filesystems
/// (`NAME_MAX` on Linux).
pub(crate) const NAME_MAX: usize = 255;

/// `name` with ` (n)` inserted before its extension: `a.txt` becomes
/// `a (2).txt`, `archive.tar.gz` becomes `archive.tar (2).gz`, and
/// `.bashrc` becomes `.bashrc (2)`. When the result would exceed
/// `NAME_MAX` (255) bytes the stem (then, if need be, the extension) is
/// shortened on a character boundary, so the name stays creatable.
pub fn numbered_name(name: &OsStr, n: u64) -> OsString {
    numbered_name_within(name, n, NAME_MAX)
}

/// [`numbered_name`] limited to `max` bytes instead of [`NAME_MAX`].
pub(crate) fn numbered_name_within(name: &OsStr, n: u64, max: usize) -> OsString {
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or(name);
    let suffix = format!(" ({n})");
    let ext = path.extension();
    let ext_len = ext.map_or(0, |e| e.len() + 1);
    let stem_room = max.saturating_sub(suffix.len() + ext_len);
    let mut out = truncate_name(stem, stem_room);
    out.push(&suffix);
    if let Some(ext) = ext {
        let ext_room = max.saturating_sub(out.len() + 1);
        out.push(".");
        out.push(truncate_name(ext, ext_room));
    }
    out
}

/// The longest prefix of `name` of at most `max` bytes that does not end
/// inside a UTF-8 sequence (so valid UTF-8 stays valid).
pub(crate) fn truncate_name(name: &OsStr, max: usize) -> OsString {
    if name.len() <= max {
        return name.to_os_string();
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = name.as_bytes();
        let mut end = max;
        // Back off over continuation bytes onto the start of a character.
        while end > 0 && bytes[end] & 0xC0 == 0x80 {
            end -= 1;
        }
        OsStr::from_bytes(&bytes[..end]).to_os_string()
    }
    #[cfg(not(unix))]
    {
        match name.to_str() {
            Some(s) => {
                let mut end = max;
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                OsString::from(&s[..end])
            }
            None => name.to_os_string(),
        }
    }
}

/// Renames `from` to `to`, failing with [`io::ErrorKind::AlreadyExists`]
/// instead of replacing an existing `to`.
///
/// On Linux this is atomic (`renameat2(RENAME_NOREPLACE)`). Where that is
/// unsupported (old kernels, some filesystems) a non-directory is moved by
/// `link` + `unlink`, which is also atomic with respect to `to`; only when
/// that fails too does it fall back to a check followed by a rename.
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| {
            CString::new(p.as_os_str().as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))
        };
        let (cfrom, cto) = (c(from)?, c(to)?);
        // SAFETY: both pointers are valid NUL-terminated strings for the
        // duration of the call; the syscall only reads them.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                cfrom.as_ptr(),
                libc::AT_FDCWD,
                cto.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {}
            _ => return Err(err),
        }
    }
    #[cfg(any(unix, windows))]
    {
        let is_dir = fs::symlink_metadata(from)?.is_dir();
        if !is_dir {
            match fs::hard_link(from, to) {
                Ok(()) => {
                    if let Err(e) = fs::remove_file(from) {
                        let _ = fs::remove_file(to);
                        return Err(e);
                    }
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                // EXDEV must surface as such for the copy fallback.
                #[cfg(unix)]
                Err(e) if e.raw_os_error() == Some(libc::EXDEV) => return Err(e),
                Err(_) => {}
            }
        }
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", to.display()),
        ));
    }
    fs::rename(from, to)
}

/// The first `dir/numbered_name(name, n)` for n = 1, 2, ... that does
/// not exist.
pub fn free_numbered_path(dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
    for n in 1.. {
        let candidate = dir.join(numbered_name(name, n));
        match fs::symlink_metadata(&candidate) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(io::Error::other("no free numbered name"))
}
