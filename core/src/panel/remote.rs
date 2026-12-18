//! SFTP panels: a panel browsing a remote host through an
//! [`SftpBackend`](crate::vfs::SftpBackend).
//!
//! Listings come only from the backend's cache
//! ([`Backend::read_dir_cached`]), so nothing here waits on the network.
//! A change to a directory that was not listed yet fails with
//! [`not_loaded_error`](crate::vfs::not_loaded_error); the caller lists
//! it on a worker thread and retries.

use super::PanelState;
use super::archive::{Frame, rows};
use crate::vfs::{Backend, Location, SftpHost, VPath};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

impl PanelState {
    /// Shows `at` (an SFTP location whose listing `backend` has cached),
    /// replacing any archive or host shown before. Commands keep running
    /// in the real directory the panel showed before.
    pub fn open_remote(&mut self, backend: Arc<dyn Backend>, at: &Location) -> io::Result<()> {
        let Some((host, path)) = at.sftp() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an SFTP location",
            ));
        };
        let dir = at.display_path();
        let rows = rows(&dir, backend.read_dir_cached(path)?);
        let local_dir = self.host_dir().to_path_buf();
        let was_virtual = self.is_virtual();
        let old = std::mem::replace(&mut self.cwd, dir);
        self.list = None;
        self.frames.clear();
        self.frames.push(Frame {
            archive: Location::Sftp {
                host: host.clone(),
                path: VPath::root(),
            },
            root: Location::sftp_root(host),
            backend,
            local_dir: Some(local_dir),
        });
        self.install_listing(rows);
        if !was_virtual {
            self.prev_dir = Some(old);
        }
        Ok(())
    }

    /// Whether the panel shows an SFTP host (possibly an archive on it).
    pub fn is_remote(&self) -> bool {
        self.frames.first().is_some_and(|f| f.local_dir.is_some())
    }

    /// The SFTP host shown, if any.
    pub fn remote_host(&self) -> Option<&SftpHost> {
        self.frames
            .first()
            .filter(|f| f.local_dir.is_some())
            .and_then(|f| f.archive.sftp())
            .map(|(host, _)| host)
    }

    /// The backend of the SFTP host shown, if any.
    pub fn remote_backend(&self) -> Option<&Arc<dyn Backend>> {
        self.frames
            .first()
            .filter(|f| f.local_dir.is_some())
            .map(|f| &f.backend)
    }

    /// The cwd as text for titles and messages: `sftp://user@host/path`
    /// for a host, the location otherwise.
    pub fn display_dir(&self) -> String {
        if self.is_virtual() {
            self.location().to_string()
        } else {
            self.cwd.display().to_string()
        }
    }

    /// Where [`change_dir`](Self::change_dir) to `target` leads, without
    /// changing anything.
    pub fn resolve_target(&self, target: &Path) -> PathBuf {
        self.clamp_remote(super::normalize_lexically(&self.cwd.join(target)))
    }

    /// Whether the cwd is the root of the SFTP host shown.
    pub(super) fn is_remote_root(&self) -> bool {
        self.frames
            .first()
            .is_some_and(|f| f.local_dir.is_some() && f.root == self.cwd)
    }

    /// `dest`, or the host's root when `dest` is an ancestor of it (`..`
    /// at the remote `/` stays there).
    pub(super) fn clamp_remote(&self, dest: PathBuf) -> PathBuf {
        match self.frames.first() {
            Some(f) if f.local_dir.is_some() && f.root.starts_with(&dest) => f.root.clone(),
            _ => dest,
        }
    }
}
