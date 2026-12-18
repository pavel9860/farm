//! [`Location`]: where a file or folder is, on the local disk, inside an
//! archive or on an SFTP host.

use super::{SftpHost, VPath};
use std::fmt;
use std::path::{Path, PathBuf};

/// Where a file or folder is.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// On the local file system.
    Local(PathBuf),
    /// Inside the archive file at `archive`.
    Archive {
        /// The archive file.
        archive: Box<Location>,
        /// The path inside it.
        inner: VPath,
    },
    /// On a remote host, over SFTP.
    Sftp {
        /// The account.
        host: SftpHost,
        /// The absolute path on the host.
        path: VPath,
    },
}

/// The first component of the synthetic local path standing for an SFTP
/// host; it contains a NUL, so no file-system call can ever reach it.
const SFTP_MARK: &str = "\0sftp";

impl Location {
    /// The root folder of the archive file at `archive`.
    pub fn archive_root(archive: Location) -> Location {
        Location::Archive {
            archive: Box::new(archive),
            inner: VPath::root(),
        }
    }

    /// The local path, if this is on the local file system.
    pub fn as_local(&self) -> Option<&Path> {
        match self {
            Location::Local(p) => Some(p),
            _ => None,
        }
    }

    /// The host and path, if on an SFTP host.
    pub fn sftp(&self) -> Option<(&SftpHost, &VPath)> {
        match self {
            Location::Sftp { host, path } => Some((host, path)),
            _ => None,
        }
    }

    /// The path inside the namespace a backend serves: the inner path of
    /// an archive location, the remote path of an SFTP one.
    pub fn backend_path(&self) -> Option<&VPath> {
        match self {
            Location::Archive { inner, .. } => Some(inner),
            Location::Sftp { path, .. } => Some(path),
            Location::Local(_) => None,
        }
    }

    /// Whether `self` and `other` are served by the same backend (the
    /// same archive file or the same SFTP account).
    pub fn same_backend(&self, other: &Location) -> bool {
        match (self, other) {
            (Location::Archive { archive: a, .. }, Location::Archive { archive: b, .. }) => a == b,
            (Location::Sftp { host: a, .. }, Location::Sftp { host: b, .. }) => a == b,
            _ => false,
        }
    }

    /// The same backend at `path`; a local location stays itself.
    pub fn with_backend_path(&self, path: VPath) -> Location {
        match self {
            Location::Archive { archive, .. } => Location::Archive {
                archive: archive.clone(),
                inner: path,
            },
            Location::Sftp { host, .. } => Location::Sftp {
                host: host.clone(),
                path,
            },
            Location::Local(p) => Location::Local(p.clone()),
        }
    }

    /// The synthetic local path standing for the root of an SFTP host.
    pub fn sftp_root(host: &SftpHost) -> PathBuf {
        let mut p = PathBuf::from(std::path::MAIN_SEPARATOR_STR);
        p.push(format!("{SFTP_MARK}{host}"));
        p
    }

    /// The archive file this location is directly inside, if any.
    pub fn archive(&self) -> Option<&Location> {
        match self {
            Location::Archive { archive, .. } => Some(archive),
            _ => None,
        }
    }

    /// The path inside the archive, if inside one.
    pub fn inner(&self) -> Option<&VPath> {
        match self {
            Location::Archive { inner, .. } => Some(inner),
            _ => None,
        }
    }

    /// The local file at the bottom of the nesting: the location itself
    /// when local, else the outermost archive file; `None` on an SFTP
    /// host.
    pub fn host_path(&self) -> Option<&Path> {
        match self {
            Location::Local(p) => Some(p),
            Location::Archive { archive, .. } => archive.host_path(),
            Location::Sftp { .. } => None,
        }
    }

    /// The child `name`; `None` if `name` is not a single plain component.
    pub fn join(&self, name: &str) -> Option<Location> {
        match self {
            Location::Local(p) => {
                let comp = Path::new(name);
                let plain = comp.components().count() == 1
                    && matches!(
                        comp.components().next(),
                        Some(std::path::Component::Normal(_))
                    );
                plain.then(|| Location::Local(p.join(name)))
            }
            Location::Archive { archive, inner } => Some(Location::Archive {
                archive: archive.clone(),
                inner: inner.join(name)?,
            }),
            Location::Sftp { host, path } => Some(Location::Sftp {
                host: host.clone(),
                path: path.join(name)?,
            }),
        }
    }

    /// The containing folder; `None` at a file-system root, at an
    /// archive's root (leaving an archive goes to its file's folder) and
    /// at an SFTP host's root.
    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::Local(p) => p.parent().map(|p| Location::Local(p.to_path_buf())),
            Location::Archive { archive, inner } => Some(Location::Archive {
                archive: archive.clone(),
                inner: inner.parent()?,
            }),
            Location::Sftp { host, path } => Some(Location::Sftp {
                host: host.clone(),
                path: path.parent()?,
            }),
        }
    }

    /// The last component's name.
    pub fn file_name(&self) -> Option<String> {
        match self {
            Location::Local(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
            Location::Archive { archive, inner } => match inner.file_name() {
                Some(n) => Some(n.to_owned()),
                None => archive.file_name(),
            },
            Location::Sftp { host, path } => Some(
                path.file_name()
                    .map_or_else(|| host.to_string(), str::to_owned),
            ),
        }
    }

    /// A local-looking path for display and as a panel's directory:
    /// the host file's path with the inner components appended. It names
    /// nothing on disk (a component is a regular file), so file-system
    /// calls on it fail instead of reaching anything. For SFTP it is
    /// [`sftp_root`](Self::sftp_root) with the remote path appended,
    /// which no file-system call accepts (it contains a NUL).
    pub fn display_path(&self) -> PathBuf {
        match self {
            Location::Local(p) => p.clone(),
            Location::Archive { archive, inner } => {
                let mut p = archive.display_path();
                p.extend(inner.components());
                p
            }
            Location::Sftp { host, path } => {
                let mut p = Location::sftp_root(host);
                p.extend(path.components());
                p
            }
        }
    }

    /// A path for showing in messages and job progress: the local path,
    /// `archive:/inner`, or the `sftp://` address. Never a file to open.
    pub fn shown(&self) -> PathBuf {
        match self {
            Location::Local(p) => p.clone(),
            other => PathBuf::from(other.to_string()),
        }
    }
}

impl fmt::Display for Location {
    /// `/home/me/a.tar.gz:/sub/b.zip:/dir`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Location::Local(p) => write!(f, "{}", p.display()),
            Location::Archive { archive, inner } => write!(f, "{archive}:{inner}"),
            Location::Sftp { host, path } => write!(f, "sftp://{host}{path}"),
        }
    }
}
