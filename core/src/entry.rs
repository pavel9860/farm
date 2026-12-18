//! Panel entry model: one row of file metadata as shown in a panel, and
//! the directory reader that produces them.

use std::ffi::{OsStr, OsString};
use std::fs::{self, FileType, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What kind of filesystem object an entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// A regular file.
    File,
    /// A directory (also used for the synthetic parent row).
    Dir,
    /// A symbolic link. `target` is the link text as stored (`None` if it
    /// could not be read); `target_is_dir` says whether following it ends
    /// at a directory; `broken` says whether following it fails.
    Symlink {
        target: Option<PathBuf>,
        target_is_dir: bool,
        broken: bool,
    },
    /// Anything else (FIFO, socket, device), or an entry whose metadata
    /// could not be read at all.
    Other,
}

/// One row of a panel.
///
/// `name` is for display only (lossy for non-UTF-8 names). Filesystem
/// operations must use `path` / `file_name`, which keep the exact bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelEntry {
    /// Display name (lossy UTF-8).
    pub name: String,
    /// Exact file name as returned by the OS. `".."` for the parent row.
    pub file_name: OsString,
    /// Full path. For the parent row this is the parent directory itself.
    pub path: PathBuf,
    /// Object kind.
    pub kind: EntryKind,
    /// Size in bytes. For a symlink that resolves, the target's size.
    pub size: u64,
    /// Modification time. For a symlink that resolves, the target's.
    pub modified: Option<SystemTime>,
    /// Unix permission bits (`mode & 0o7777`) of the entry itself; `None`
    /// on other platforms or when metadata is unavailable.
    pub mode: Option<u32>,
    /// Hidden: dot-prefixed on Unix (or flagged hidden on macOS), hidden or
    /// system attribute on Windows.
    pub hidden: bool,
    /// True only for the synthetic ".." row.
    pub is_parent: bool,
}

impl PanelEntry {
    /// True for directories and for symlinks that resolve to a directory,
    /// i.e. anything that can be entered.
    pub fn is_dir(&self) -> bool {
        match self.kind {
            EntryKind::Dir => true,
            EntryKind::Symlink { target_is_dir, .. } => target_is_dir,
            _ => false,
        }
    }

    /// The text after the last dot of the display name's final component,
    /// if there is a non-empty stem before it and a non-empty extension
    /// after it (`.bashrc` and `archive.` have none). Never set for the
    /// parent row. (Rows of a temporary panel are named by relative path.)
    pub fn extension(&self) -> Option<&str> {
        if self.is_parent {
            return None;
        }
        let base = self.name.rsplit(['/', std::path::MAIN_SEPARATOR]).next()?;
        match base.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => Some(ext),
            _ => None,
        }
    }

    /// Builds the entry for `path`, whose final component is `file_name`,
    /// from its `symlink_metadata` result. `file_type` is a fallback used
    /// when the metadata could not be read. Never fails: an unreadable
    /// entry becomes kind `Other` (or its known type) with size 0.
    pub(crate) fn from_metadata(
        path: PathBuf,
        file_name: OsString,
        metadata: io::Result<Metadata>,
        file_type: Option<FileType>,
    ) -> PanelEntry {
        let name = file_name.to_string_lossy().into_owned();
        let mut entry = PanelEntry {
            hidden: is_hidden(&file_name, metadata.as_ref().ok()),
            name,
            file_name,
            path,
            kind: EntryKind::Other,
            size: 0,
            modified: None,
            mode: None,
            is_parent: false,
        };
        let meta = match metadata {
            Ok(meta) => meta,
            Err(_) => {
                entry.kind = match file_type {
                    Some(ft) if ft.is_dir() => EntryKind::Dir,
                    Some(ft) if ft.is_file() => EntryKind::File,
                    _ => EntryKind::Other,
                };
                return entry;
            }
        };
        entry.mode = permission_bits(&meta);
        let ft = meta.file_type();
        if ft.is_symlink() {
            let target = fs::read_link(&entry.path).ok();
            match fs::metadata(&entry.path) {
                Ok(resolved) => {
                    entry.size = resolved.len();
                    entry.modified = resolved.modified().ok();
                    entry.kind = EntryKind::Symlink {
                        target,
                        target_is_dir: resolved.is_dir(),
                        broken: false,
                    };
                }
                Err(_) => {
                    entry.size = meta.len();
                    entry.modified = meta.modified().ok();
                    entry.kind = EntryKind::Symlink {
                        target,
                        target_is_dir: false,
                        broken: true,
                    };
                }
            }
            return entry;
        }
        entry.size = meta.len();
        entry.modified = meta.modified().ok();
        entry.kind = if ft.is_dir() {
            EntryKind::Dir
        } else if ft.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        entry
    }

    pub(crate) fn parent_row(parent: &Path) -> PanelEntry {
        PanelEntry {
            name: "..".to_owned(),
            file_name: OsString::from(".."),
            path: parent.to_path_buf(),
            kind: EntryKind::Dir,
            size: 0,
            modified: None,
            mode: None,
            hidden: false,
            is_parent: true,
        }
    }
}

#[cfg(unix)]
fn permission_bits(meta: &Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn permission_bits(_meta: &Metadata) -> Option<u32> {
    None
}

/// Whether an entry counts as hidden: the hidden or system attribute
/// when metadata is available (Far's "hidden and system files"),
/// otherwise a leading dot.
#[cfg(windows)]
pub(crate) fn is_hidden(file_name: &OsStr, metadata: Option<&Metadata>) -> bool {
    use std::os::windows::fs::MetadataExt;
    match metadata {
        Some(meta) => hidden_attributes(meta.file_attributes()),
        None => file_name.as_encoded_bytes().first() == Some(&b'.'),
    }
}

/// Whether Windows file attributes mark an entry hidden or system.
pub fn hidden_attributes(attributes: u32) -> bool {
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// Whether an entry counts as hidden: a leading dot, or the `UF_HIDDEN`
/// flag Finder honours (`chflags hidden`, as on `~/Library`).
#[cfg(target_os = "macos")]
pub(crate) fn is_hidden(file_name: &OsStr, metadata: Option<&Metadata>) -> bool {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    file_name.as_encoded_bytes().first() == Some(&b'.')
        || metadata.is_some_and(|m| m.st_flags() & UF_HIDDEN != 0)
}

/// Whether an entry counts as hidden: a leading dot.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn is_hidden(file_name: &OsStr, _metadata: Option<&Metadata>) -> bool {
    file_name.as_encoded_bytes().first() == Some(&b'.')
}

/// Reads `dir` into panel entries, in the order the OS returns them.
///
/// Unless `dir` is a filesystem root, the first row is the synthetic
/// parent entry (`is_parent`, name `".."`, path `dir.parent()`). `dir`
/// should already be absolute and normalized; the parent row is derived
/// lexically from it.
///
/// Only failing to open the directory is an error. An entry whose
/// metadata cannot be read is still listed (see [`EntryKind::Other`]),
/// and an entry the OS fails to yield at all is skipped.
pub fn read_directory(dir: &Path) -> io::Result<Vec<PanelEntry>> {
    let reader = fs::read_dir(dir)?;
    let mut entries = Vec::new();
    if let Some(parent) = dir.parent() {
        entries.push(PanelEntry::parent_row(parent));
    }
    for dirent in reader.flatten() {
        let path = dirent.path();
        let metadata = fs::symlink_metadata(&path);
        let file_type = dirent.file_type().ok();
        entries.push(PanelEntry::from_metadata(
            path,
            dirent.file_name(),
            metadata,
            file_type,
        ));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_system_attributes_hide() {
        assert!(!hidden_attributes(0x20), "archive only");
        assert!(!hidden_attributes(0x1 | 0x10), "read-only folder");
        assert!(hidden_attributes(0x2));
        assert!(hidden_attributes(0x4));
        assert!(hidden_attributes(0x2 | 0x4 | 0x20));
    }

    #[test]
    fn unreadable_metadata_degrades_to_an_entry_instead_of_failing() {
        let err = io::Error::from(io::ErrorKind::PermissionDenied);
        let e = PanelEntry::from_metadata(
            PathBuf::from("/nowhere/ghost"),
            OsString::from("ghost"),
            Err(err),
            None,
        );
        assert_eq!(e.kind, EntryKind::Other);
        assert_eq!(e.size, 0);
        assert_eq!(e.modified, None);
        assert_eq!(e.name, "ghost");
        assert!(!e.is_dir());
    }

    #[test]
    fn unreadable_metadata_keeps_the_type_reported_by_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let ft = fs::symlink_metadata(dir.path()).unwrap().file_type();
        let err = io::Error::from(io::ErrorKind::PermissionDenied);
        let e = PanelEntry::from_metadata(
            dir.path().join("x"),
            OsString::from("x"),
            Err(err),
            Some(ft),
        );
        assert_eq!(e.kind, EntryKind::Dir);
        assert!(e.is_dir());
    }
}
