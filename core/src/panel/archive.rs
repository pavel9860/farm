//! Archive panels: a panel browsing the inside of an archive (or of an
//! archive inside one) through a [`Backend`].
//!
//! The panel's cwd is then a synthetic path, the archive's own path with
//! the inner path appended (`/x/a.zip/docs`), and every row's `path` lies
//! below it. Such paths never exist on disk (an archive is a file), so
//! filesystem calls on them fail instead of touching anything; callers
//! map them to [`Location`]s with [`PanelState::location_of`]. Changing
//! to a directory above an archive's root leaves it, with the cursor on
//! the archive.
//!
//! An SFTP panel is the same mechanism with one frame for the host (see
//! [`PanelState::open_remote`]): its root is the synthetic path from
//! [`Location::sftp_root`], whose NUL byte makes every filesystem call
//! on it fail.

use super::PanelState;
use crate::entry::{EntryKind, PanelEntry, is_hidden};
use crate::vfs::{Backend, Location, VPath, VfsEntry, VfsKind};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// One open archive.
#[derive(Clone)]
pub(super) struct Frame {
    /// Where the archive file itself is; for an SFTP host, its root.
    pub(super) archive: Location,
    /// Synthetic path of the archive's root.
    pub(super) root: PathBuf,
    pub(super) backend: Arc<dyn Backend>,
    /// For an SFTP host: the real directory commands run in.
    pub(super) local_dir: Option<PathBuf>,
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("archive", &self.archive)
            .field("format", &self.backend.format_name())
            .finish()
    }
}

/// Converts archive rows into panel rows below the synthetic `dir`,
/// after a parent row.
pub(super) fn rows(dir: &Path, entries: Vec<VfsEntry>) -> Vec<PanelEntry> {
    let mut out = Vec::with_capacity(entries.len() + 1);
    if let Some(parent) = dir.parent() {
        out.push(PanelEntry::parent_row(parent));
    }
    for e in entries {
        let file_name = OsString::from(&e.name);
        let kind = match e.kind {
            VfsKind::File => EntryKind::File,
            VfsKind::Dir => EntryKind::Dir,
            VfsKind::Symlink { target } => EntryKind::Symlink {
                target: Some(PathBuf::from(target)),
                target_is_dir: e.link_to_dir,
                broken: false,
            },
            VfsKind::Other => EntryKind::Other,
        };
        out.push(PanelEntry {
            hidden: is_hidden(&file_name, None),
            path: dir.join(&e.name),
            name: e.name,
            file_name,
            kind,
            size: e.size,
            modified: e.modified,
            mode: e.mode,
            is_parent: false,
        });
    }
    out
}

/// The inner path of synthetic `path` below `root`, if it lies there.
fn inner_of(root: &Path, path: &Path) -> Option<VPath> {
    let rel = path.strip_prefix(root).ok()?;
    let mut inner = VPath::root();
    for c in rel.components() {
        match c {
            Component::Normal(name) => inner = inner.join(name.to_str()?)?,
            _ => return None,
        }
    }
    Some(inner)
}

/// Where a change to `dest` leads.
pub(super) enum Target {
    /// Inside open archive number `depth - 1`, listing `rows`.
    Inside { depth: usize, rows: Vec<PanelEntry> },
    /// Out of every archive, to a real directory.
    Outside,
}

impl PanelState {
    /// Shows the root of the archive at `archive` (a file in this panel,
    /// or inside the archive it shows) read through `backend`. The cursor
    /// goes to the first row; leaving the archive puts it back on the
    /// archive.
    pub fn open_archive(&mut self, archive: Location, backend: Arc<dyn Backend>) -> io::Result<()> {
        let root = archive.display_path();
        let rows = rows(&root, backend.read_dir(&VPath::root())?);
        let old = std::mem::replace(&mut self.cwd, root.clone());
        self.list = None;
        self.frames.push(Frame {
            archive,
            root,
            backend,
            local_dir: None,
        });
        self.install_listing(rows);
        if self.frames.len() == 1 {
            self.prev_dir = Some(old);
        }
        Ok(())
    }

    /// Whether the panel shows the inside of an archive.
    pub fn is_archive(&self) -> bool {
        self.frames.last().is_some_and(|f| f.local_dir.is_none())
    }

    /// Whether the panel shows something other than a real directory: an
    /// archive or an SFTP host.
    pub fn is_virtual(&self) -> bool {
        !self.frames.is_empty()
    }

    /// The real directory holding the outermost open archive, the
    /// directory shown before an SFTP host was opened, or the cwd when
    /// neither is open. Commands run here.
    pub fn host_dir(&self) -> &Path {
        match self.frames.first() {
            Some(Frame {
                local_dir: Some(dir),
                ..
            }) => dir,
            Some(f) => f.root.parent().unwrap_or(&f.root),
            None => &self.cwd,
        }
    }

    /// The backend of the innermost open archive.
    pub fn archive_backend(&self) -> Option<&Arc<dyn Backend>> {
        self.frames.last().map(|f| &f.backend)
    }

    /// The current directory as a [`Location`].
    pub fn location(&self) -> Location {
        self.location_of(&self.cwd.clone())
    }

    /// Maps a path shown in this panel (the cwd, a row's `path`) to the
    /// [`Location`] it stands for; real paths map to themselves.
    pub fn location_of(&self, path: &Path) -> Location {
        for f in self.frames.iter().rev() {
            if let Some(inner) = inner_of(&f.root, path) {
                if f.local_dir.is_some() {
                    return f.archive.with_backend_path(inner);
                }
                return Location::Archive {
                    archive: Box::new(f.archive.clone()),
                    inner,
                };
            }
        }
        Location::Local(path.to_path_buf())
    }

    /// [`targets`](Self::targets) as locations.
    pub fn target_locations(&self) -> Vec<Location> {
        self.targets().iter().map(|p| self.location_of(p)).collect()
    }

    /// Resolves a change to synthetic or real `dest` without changing
    /// anything.
    pub(super) fn archive_target(&self, dest: &Path) -> io::Result<Target> {
        for (i, f) in self.frames.iter().enumerate().rev() {
            if let Some(inner) = inner_of(&f.root, dest) {
                let entries = if f.local_dir.is_some() {
                    f.backend.read_dir_cached(&inner)?
                } else {
                    f.backend.read_dir(&inner)?
                };
                let rows = rows(dest, entries);
                return Ok(Target::Inside { depth: i + 1, rows });
            }
            if dest.starts_with(&f.root) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the name cannot be shown here",
                ));
            }
        }
        Ok(Target::Outside)
    }

    /// Drops archives deeper than `depth`.
    pub(super) fn keep_frames(&mut self, depth: usize) {
        self.frames.truncate(depth);
    }

    /// Re-lists the archive directory from the (cached) index; leaves the
    /// archive when its file is gone.
    pub(super) fn refresh_archive(&mut self) -> Option<io::Result<super::RefreshReport>> {
        let first = self.frames.first()?;
        if first
            .archive
            .host_path()
            .is_some_and(|p| std::fs::symlink_metadata(p).is_err())
        {
            let host = self.host_dir().to_path_buf();
            return Some(self.change_dir(&host).map(|()| super::RefreshReport {
                relocated: Some(host),
                ..super::RefreshReport::default()
            }));
        }
        let dest = self.cwd.clone();
        Some(match self.archive_target(&dest) {
            Ok(Target::Inside { rows, .. }) => Ok(self.apply_refresh(rows)),
            Ok(Target::Outside) => Ok(super::RefreshReport::default()),
            Err(e) => Err(e),
        })
    }
}
