//! Conversions between SFTP and farm's types, and the streams of remote
//! files.

use super::rt;
use crate::vfs::{VfsEntry, VfsKind, cancelled_error};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File;
use russh_sftp::protocol::{FileAttributes, StatusCode};
use std::io::{self, Read};
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Largest block one read call asks for.
pub(super) const READ_BLOCK: usize = 256 << 10;

/// Maps an SFTP error to an I/O error.
pub(crate) fn io_error(err: SftpError) -> io::Error {
    match err {
        SftpError::Status(s) => {
            let kind = match s.status_code {
                StatusCode::NoSuchFile => io::ErrorKind::NotFound,
                StatusCode::PermissionDenied => io::ErrorKind::PermissionDenied,
                StatusCode::OpUnsupported => io::ErrorKind::Unsupported,
                StatusCode::Eof => io::ErrorKind::UnexpectedEof,
                StatusCode::NoConnection | StatusCode::ConnectionLost => {
                    io::ErrorKind::ConnectionAborted
                }
                _ => io::ErrorKind::Other,
            };
            let text = if s.error_message.is_empty() {
                s.status_code.to_string()
            } else {
                s.error_message
            };
            io::Error::new(kind, text)
        }
        SftpError::IO(text) => io::Error::new(io::ErrorKind::ConnectionAborted, text),
        SftpError::Timeout => io::Error::new(io::ErrorKind::TimedOut, "the server did not answer"),
        other => io::Error::other(other.to_string()),
    }
}

/// Whether `err` means the connection is unusable.
pub(super) fn is_dead(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::TimedOut
            | io::ErrorKind::NotConnected
    )
}

pub(super) fn time_of(secs: Option<u32>) -> Option<SystemTime> {
    secs.map(|s| UNIX_EPOCH + Duration::from_secs(u64::from(s)))
}

pub(super) fn secs_of(t: SystemTime) -> u32 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(u64::from(u32::MAX)) as u32)
        .unwrap_or(0)
}

/// Builds an entry from attributes; `target` for links.
pub(super) fn entry(
    name: String,
    attrs: &FileAttributes,
    target: Option<String>,
    to_dir: bool,
) -> VfsEntry {
    let ft = attrs.file_type();
    let kind = if ft.is_dir() {
        VfsKind::Dir
    } else if ft.is_symlink() {
        VfsKind::Symlink {
            target: target.unwrap_or_default(),
        }
    } else if ft.is_file() {
        VfsKind::File
    } else {
        VfsKind::Other
    };
    VfsEntry {
        name,
        size: if kind == VfsKind::File {
            attrs.len()
        } else {
            0
        },
        kind,
        modified: time_of(attrs.mtime),
        mode: attrs.permissions.map(|p| p & 0o7777),
        encrypted: false,
        link_to_dir: to_dir,
    }
}

/// A stream of a remote file; each read stops as soon as the cancel flag
/// (owned, or borrowed for the stream's life) is set.
pub struct RemoteReader<C: Deref<Target = AtomicBool> = Arc<AtomicBool>> {
    pub(super) file: Option<File>,
    pub(super) what: String,
    pub(super) timeout: Duration,
    pub(super) cancel: C,
}

impl<C: Deref<Target = AtomicBool>> Read for RemoteReader<C> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let Some(mut file) = self.file.take() else {
            return Err(io::Error::other("the remote file is closed after an error"));
        };
        let want = buf.len().min(READ_BLOCK);
        let (file, data) = rt::call(
            &self.what,
            async move {
                let mut b = vec![0u8; want];
                let r = file.read(&mut b).await.map(|n| {
                    b.truncate(n);
                    b
                });
                (file, r)
            },
            self.timeout,
            &self.cancel,
        )?;
        self.file = Some(file);
        let data = data?;
        buf[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }
}

/// A remote file being written.
pub struct RemoteWriter {
    pub(super) file: Option<File>,
    pub(super) what: String,
    pub(super) timeout: Duration,
    pub(super) cancel: Arc<AtomicBool>,
}

impl RemoteWriter {
    /// Writes all of `data`.
    pub fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(cancelled_error());
        }
        let Some(mut file) = self.file.take() else {
            return Err(io::Error::other("the remote file is closed after an error"));
        };
        let owned = data.to_vec();
        let (file, r) = rt::call(
            &self.what,
            async move {
                let r = file.write_all(&owned).await;
                (file, r)
            },
            self.timeout,
            &self.cancel,
        )?;
        self.file = Some(file);
        r
    }

    /// Flushes and closes the file, waiting for the server to confirm
    /// every write.
    pub fn finish(mut self) -> io::Result<()> {
        let Some(file) = self.file.take() else {
            return Err(io::Error::other("the remote file is closed after an error"));
        };
        rt::call(
            &self.what,
            async move { file.close().await },
            self.timeout,
            &self.cancel,
        )?
    }
}
