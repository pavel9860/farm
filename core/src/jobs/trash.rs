//! Moving items to the trash.
//!
//! On Linux and other non-macOS unix systems this implements the
//! freedesktop.org Trash specification 1.0: items on the home trash's
//! filesystem go to `$XDG_DATA_HOME/Trash` (default
//! `~/.local/share/Trash`); items on other filesystems go to
//! `$topdir/.Trash/$uid` (when an administrator created a sticky
//! `.Trash`) or else `$topdir/.Trash-$uid`, where `$topdir` is the mount
//! point. Each item is renamed into `files/` after its `info/*.trashinfo`
//! record is created exclusively; it is never copied. On macOS and
//! Windows the platform recycle bin is used.

use crate::undo::UndoOp;
use std::io;
use std::path::Path;

#[cfg(all(unix, not(target_os = "macos")))]
pub use freedesktop::{home_trash_dir, move_to_trash_with_home, trash_with_home};

/// Moves `path` (a symbolic link itself, not its target) to the current
/// user's trash.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        move_to_trash_with_home(path, &home_trash_dir()?).map(drop)
    }
    #[cfg(windows)]
    {
        trash::delete(path).map_err(|e| io::Error::other(e.to_string()))
    }
    #[cfg(target_os = "macos")]
    {
        // NSFileManager rather than scripting Finder: no automation
        // permission prompt and no sound, at the cost of "Put Back".
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::new();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context
            .delete(path)
            .map_err(|e| io::Error::other(e.to_string()))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "trash is not supported on this platform",
        ))
    }
}

/// Like [`move_to_trash`], and returns the step that restores the item
/// where the platform makes that possible (not on macOS and Windows).
pub(crate) fn move_to_trash_undoable(path: &Path) -> io::Result<Option<UndoOp>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        trash_with_home(path, &home_trash_dir()?).map(Some)
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        move_to_trash(path).map(|()| None)
    }
}

/// Whether the trash record `info` still describes an item trashed from
/// `original`. A record that is gone or names another path means the
/// trashed entry was restored or purged and its name reused since.
pub(crate) fn record_names(info: &Path, original: &Path) -> io::Result<bool> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        freedesktop::record_names(info, original)
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (info, original);
        Ok(true)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod freedesktop {
    use crate::fileops::{NAME_MAX, numbered_name_within, rename_noreplace, truncate_name};
    use crate::undo::UndoOp;
    use std::env;
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, DirBuilder, File, OpenOptions};
    use std::io::{self, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// The home trash directory: `$XDG_DATA_HOME/Trash` if that variable
    /// holds an absolute path, else `$HOME/.local/share/Trash`.
    pub fn home_trash_dir() -> io::Result<PathBuf> {
        if let Some(data) = env::var_os("XDG_DATA_HOME").map(PathBuf::from)
            && data.is_absolute()
        {
            return Ok(data.join("Trash"));
        }
        match env::var_os("HOME") {
            Some(home) if !home.is_empty() => Ok(PathBuf::from(home).join(".local/share/Trash")),
            _ => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "trash is unavailable: HOME is not set",
            )),
        }
    }

    /// Moves `path` to the trash, using `home_trash` as the home trash
    /// directory, and returns where the item now lives (inside a
    /// `files/` directory).
    pub fn move_to_trash_with_home(path: &Path, home_trash: &Path) -> io::Result<PathBuf> {
        trash_item(path, home_trash).map(|t| t.trashed)
    }

    /// Like [`move_to_trash_with_home`], and returns the step that restores
    /// the item: an [`UndoOp::Trashed`] whose `original` is the item's path
    /// with its directory canonicalized, as written in its `.trashinfo`.
    pub fn trash_with_home(path: &Path, home_trash: &Path) -> io::Result<UndoOp> {
        trash_item(path, home_trash).map(|t| UndoOp::Trashed {
            original: t.original,
            trashed_as: t.trashed,
            info_file: Some(t.info),
        })
    }

    /// Where a trashed item came from and where it and its record are.
    struct TrashedItem {
        original: PathBuf,
        trashed: PathBuf,
        info: PathBuf,
    }

    fn trash_item(path: &Path, home_trash: &Path) -> io::Result<TrashedItem> {
        let meta = fs::symlink_metadata(path)?;
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot trash an entry with no name",
            )
        })?;
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => fs::canonicalize(p)?,
            _ => env::current_dir()?,
        };
        let item = parent.join(name);
        let trash = trash_dir_for(&item, &parent, meta.dev(), home_trash)?;
        let files = trash.join("files");
        let info = trash.join("info");
        create_private_dir(&files, true)?;
        create_private_dir(&info, true)?;
        let (trashed_name, info_path, mut info_file) = reserve_name(&files, &info, name)?;
        let record = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            percent_encode(item.as_os_str()),
            local_timestamp()?
        );
        let trashed = files.join(trashed_name);
        let moved = info_file
            .write_all(record.as_bytes())
            .and_then(|()| rename_noreplace(&item, &trashed));
        if let Err(e) = moved {
            let _ = fs::remove_file(&info_path);
            if e.raw_os_error() == Some(libc::EXDEV) {
                return Err(io::Error::new(
                    io::ErrorKind::CrossesDevices,
                    format!(
                        "trash is unavailable on the filesystem of {}: {e}",
                        item.display()
                    ),
                ));
            }
            return Err(e);
        }
        Ok(TrashedItem {
            original: item,
            trashed,
            info: info_path,
        })
    }

    fn create_private_dir(path: &Path, recursive: bool) -> io::Result<()> {
        DirBuilder::new()
            .recursive(recursive)
            .mode(0o700)
            .create(path)
    }

    fn trash_dir_for(
        item: &Path,
        parent: &Path,
        dev: u64,
        home_trash: &Path,
    ) -> io::Result<PathBuf> {
        if nearest_existing_dev(home_trash)? == dev {
            return Ok(home_trash.to_path_buf());
        }
        topdir_trash(&mount_point(parent, dev)).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "trash is unavailable on the filesystem of {}: {e}",
                    item.display()
                ),
            )
        })
    }

    fn nearest_existing_dev(path: &Path) -> io::Result<u64> {
        let mut probe = path;
        loop {
            match fs::metadata(probe) {
                Ok(meta) => return Ok(meta.dev()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    probe = probe.parent().ok_or(e)?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The topmost ancestor of `dir` on device `dev`.
    fn mount_point(dir: &Path, dev: u64) -> PathBuf {
        let mut top = dir;
        while let Some(up) = top.parent() {
            match fs::metadata(up) {
                Ok(meta) if meta.dev() == dev => top = up,
                _ => break,
            }
        }
        top.to_path_buf()
    }

    fn topdir_trash(top: &Path) -> io::Result<PathBuf> {
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        let admin = top.join(".Trash");
        if let Ok(meta) = fs::symlink_metadata(&admin)
            && meta.is_dir()
            && meta.mode() & 0o1000 != 0
        {
            let user = admin.join(uid.to_string());
            if create_private_dir(&user, true).is_ok() && is_private_dir(&user, uid) {
                return Ok(user);
            }
        }
        let own = top.join(format!(".Trash-{uid}"));
        match create_private_dir(&own, false) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
            _ if is_private_dir(&own, uid) => Ok(own),
            _ => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} is not a directory owned by the current user",
                    own.display()
                ),
            )),
        }
    }

    fn is_private_dir(path: &Path, uid: u32) -> bool {
        fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == uid)
    }

    const INFO_SUFFIX: &str = ".trashinfo";

    /// Picks a name free in both `files/` and `info/` and claims it by
    /// creating its info file exclusively. Names are shortened so that the
    /// info file's name (the name plus `.trashinfo`) fits `NAME_MAX`; the
    /// original name is kept in the record's `Path=`.
    fn reserve_name(
        files: &Path,
        info: &Path,
        name: &OsStr,
    ) -> io::Result<(OsString, PathBuf, File)> {
        let max = NAME_MAX - INFO_SUFFIX.len();
        for n in 0.. {
            let candidate = if n == 0 {
                truncate_name(name, max)
            } else {
                numbered_name_within(name, n, max)
            };
            let mut info_name = candidate.clone();
            info_name.push(INFO_SUFFIX);
            let info_path = info.join(info_name);
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&info_path);
            match file {
                Ok(file) => {
                    if fs::symlink_metadata(files.join(&candidate)).is_ok() {
                        drop(file);
                        let _ = fs::remove_file(&info_path);
                        continue;
                    }
                    return Ok((candidate, info_path, file));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("no free name in the trash"))
    }

    /// See [`super::record_names`].
    pub(super) fn record_names(info: &Path, original: &Path) -> io::Result<bool> {
        let text = match fs::read(info) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        let expected = format!("Path={}", percent_encode(original.as_os_str()));
        Ok(text
            .split(|&b| b == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .any(|line| line == expected.as_bytes()))
    }

    /// URI-escapes every byte except unreserved characters and `/`.
    fn percent_encode(path: &OsStr) -> String {
        let mut out = String::new();
        for &b in path.as_bytes() {
            if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    /// The current local time as `YYYY-MM-DDThh:mm:ss`.
    fn local_timestamp() -> io::Result<String> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // SAFETY: all-zero bytes are a valid `timespec`.
        let mut now: libc::timespec = unsafe { std::mem::zeroed() };
        now.tv_sec = secs.try_into().map_err(io::Error::other)?;
        // SAFETY: `tm` is plain old data for which all-zero bytes (a null
        // zone pointer) are valid, and localtime_r only writes into it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are valid for the duration of the call.
        if unsafe { libc::localtime_r(&now.tv_sec, &mut tm) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        ))
    }
}
