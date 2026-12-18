//! The virtual file system: archives and remote hosts (SFTP) browsed
//! like folders.
//!
//! A [`Location`] names a file or folder anywhere farm can reach: on the
//! local disk, inside an archive (which may itself sit inside another
//! archive), or on an SFTP host. A [`Backend`] serves one namespace (one
//! open archive, one SFTP account); the
//! [`Vfs`] resolver maps locations to backends, opening and caching them
//! as needed. Nested archives and entries that must exist as real files
//! (for the viewer or an external program) are copied to a private
//! temporary folder that is removed when the last [`Vfs`] handle drops.
//!
//! Every archive backend is read-only; SFTP ([`sftp`]) can be written.
//! Opening an archive reads its whole directory once ([`Vfs::backend`]);
//! that can take a while for a compressed tar, which has to be
//! decompressed from start to end, so it belongs on a worker thread.
//! Listing and stat calls on an open archive are in-memory; SFTP calls go
//! over the network and also belong on worker threads.
//!
//! Untrusted entry names are made safe by [`VPath::from_entry_name`];
//! entries it refuses, duplicates and entries below a non-folder are
//! hidden. Symbolic links inside archives are listed but never followed.
//! Decompression is bounded by [`Limits`].

mod external;
mod format;
mod index;
mod limits;
mod location;
mod path;
pub mod sftp;
mod single;
mod tar;
mod zip;

pub use external::{ExternalTool, ToolKind, find_tool};
pub use format::{ArchiveFormat, Compression, detect, has_archive_suffix};
pub use limits::{
    Cancelled, LimitExceeded, Limits, NotLoaded, cancelled_error, is_cancelled, is_limit_error,
    is_not_loaded, limit_error, not_loaded_error,
};
pub use location::Location;
pub use path::{NameError, VPath, resolve_link};
pub use sftp::{SftpBackend, SftpHost};

pub(crate) use limits::Guard;
pub(crate) use zip::civil_from_days;

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::SystemTime;

/// What kind of object an entry is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VfsKind {
    /// A regular file.
    File,
    /// A folder.
    Dir,
    /// A symbolic link with its stored target; never followed.
    Symlink {
        /// The link text as stored.
        target: String,
    },
    /// Anything else (device, FIFO, hard link record).
    Other,
}

/// Metadata of one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsEntry {
    /// The last path component; empty for a root.
    pub name: String,
    /// The object kind.
    pub kind: VfsKind,
    /// Size in bytes of a file's data; 0 for anything else.
    pub size: u64,
    /// Modification time, when known.
    pub modified: Option<SystemTime>,
    /// Unix permission bits, when known.
    pub mode: Option<u32>,
    /// The entry's data is encrypted and cannot be read.
    pub encrypted: bool,
    /// A symbolic link whose target is a folder (known for remote
    /// listings; always false in archives).
    pub link_to_dir: bool,
}

impl VfsEntry {
    /// Whether this is a folder.
    pub fn is_dir(&self) -> bool {
        self.kind == VfsKind::Dir
    }
}

/// The callback of [`Backend::read_many`]: gets each file's path and its
/// data (or the error opening it) and returns whether to go on.
pub type Visit<'a> = dyn FnMut(&VPath, io::Result<&mut dyn Read>) -> bool + 'a;

/// One namespace of files: an open archive (or, later, a remote host).
pub trait Backend: Send + Sync {
    /// A short description of the format, e.g. `tar.gz`.
    fn format_name(&self) -> String;
    /// The entries of folder `path`.
    fn read_dir(&self, path: &VPath) -> io::Result<Vec<VfsEntry>>;
    /// The entry at `path`.
    fn stat(&self, path: &VPath) -> io::Result<VfsEntry>;
    /// A stream of the file at `path`. Folders, links and encrypted
    /// entries are errors.
    fn open(&self, path: &VPath) -> io::Result<Box<dyn Read + Send>>;
    /// Reads the files `paths`, calling `visit` once per file, in the
    /// order cheapest for the backend (storage order for compressed tars,
    /// which are then decompressed only once), until `visit` returns
    /// false. An error that ends the whole pass is returned.
    fn read_many(&self, paths: &[VPath], visit: &mut Visit<'_>) -> io::Result<()> {
        for path in paths {
            let opened = self.open(path);
            let keep_going = match opened {
                Ok(mut reader) => visit(path, Ok(&mut *reader)),
                Err(err) => visit(path, Err(err)),
            };
            if !keep_going {
                break;
            }
        }
        Ok(())
    }
    /// `path` and everything below it, parents before children.
    fn walk(&self, path: &VPath) -> io::Result<Vec<(VPath, VfsEntry)>> {
        let mut out = vec![(path.clone(), self.stat(path)?)];
        let mut at = 0;
        while at < out.len() {
            if out[at].1.is_dir() {
                let dir = out[at].0.clone();
                for e in self.read_dir(&dir)? {
                    if let Some(child) = dir.join(&e.name) {
                        out.push((child, e));
                    }
                }
            }
            at += 1;
        }
        Ok(out)
    }
    /// Entries left out of the listing, with the reason.
    fn hidden(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Whether the namespace can be written; archives cannot.
    fn is_read_only(&self) -> bool {
        true
    }
    /// Whether calls go over the network (and must stay off the UI
    /// thread even for listing).
    fn is_remote(&self) -> bool {
        false
    }
    /// The entries of folder `path` without any I/O: in-memory backends
    /// list it, remote ones answer from their cache or fail with
    /// [`not_loaded_error`].
    fn read_dir_cached(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        self.read_dir(path)
    }
    /// This backend as an SFTP connection, if it is one.
    fn as_sftp(&self) -> Option<&SftpBackend> {
        None
    }
}

/// A cached backend and the archive file's identity when it was opened.
struct Cached {
    backend: Arc<dyn Backend>,
    stamp: Option<(u64, Option<SystemTime>)>,
}

struct Inner {
    limits: Limits,
    backends: Mutex<HashMap<Location, Cached>>,
    sftp: Mutex<HashMap<SftpHost, Arc<SftpBackend>>>,
    files: Mutex<HashMap<Location, PathBuf>>,
    temp: Mutex<Option<tempfile::TempDir>>,
    seq: AtomicU64,
    tool: OnceLock<Option<ExternalTool>>,
}

/// Resolves [`Location`]s to backends; cheap to clone, shared between the
/// UI and worker threads.
#[derive(Clone)]
pub struct Vfs {
    inner: Arc<Inner>,
}

impl fmt::Debug for Vfs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vfs")
            .field("limits", &self.inner.limits)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Vfs {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for Vfs {}

impl Default for Vfs {
    fn default() -> Self {
        Vfs::new(Limits::default())
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn stamp_of(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    fs::metadata(path)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

impl Vfs {
    /// A resolver with these limits.
    pub fn new(limits: Limits) -> Vfs {
        Vfs {
            inner: Arc::new(Inner {
                limits,
                backends: Mutex::new(HashMap::new()),
                sftp: Mutex::new(HashMap::new()),
                files: Mutex::new(HashMap::new()),
                temp: Mutex::new(None),
                seq: AtomicU64::new(0),
                tool: OnceLock::new(),
            }),
        }
    }

    /// The limits in force.
    pub fn limits(&self) -> Limits {
        self.inner.limits
    }

    /// The external program used for 7z and rar, if one is installed.
    pub fn external_tool(&self) -> Option<&ExternalTool> {
        self.inner.tool.get_or_init(find_tool).as_ref()
    }

    /// The backend of the archive file at `archive`, from the cache when
    /// the file has not changed, else opened now (blocking: may read the
    /// whole archive). Nested archives are first copied out of their
    /// container. `cancel` stops the work with a [`cancelled_error`].
    pub fn backend(&self, archive: &Location, cancel: &AtomicBool) -> io::Result<Arc<dyn Backend>> {
        if archive.host_path().is_none()
            && let Some(cached) = lock(&self.inner.backends).get(archive)
        {
            return Ok(Arc::clone(&cached.backend));
        }
        let local = self.materialize(archive, cancel)?;
        let stamp = stamp_of(&local);
        if let Some(cached) = lock(&self.inner.backends).get(archive)
            && cached.stamp == stamp
        {
            return Ok(Arc::clone(&cached.backend));
        }
        let backend = self.open_archive(archive, &local, cancel)?;
        lock(&self.inner.backends).insert(
            archive.clone(),
            Cached {
                backend: Arc::clone(&backend),
                stamp,
            },
        );
        Ok(backend)
    }

    /// The cached backend of `archive`, without touching the disk.
    pub fn cached_backend(&self, archive: &Location) -> Option<Arc<dyn Backend>> {
        lock(&self.inner.backends)
            .get(archive)
            .map(|c| Arc::clone(&c.backend))
    }

    fn open_archive(
        &self,
        archive: &Location,
        local: &Path,
        cancel: &AtomicBool,
    ) -> io::Result<Arc<dyn Backend>> {
        let limits = self.inner.limits;
        let format = detect(local)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "not an archive farm can open (zip, tar, tar.gz/bz2/xz/zst, 7z, rar)",
            )
        })?;
        let name = archive.file_name().unwrap_or_default();
        Ok(match format {
            ArchiveFormat::Zip => Arc::new(zip::ZipBackend::open(local, limits)?),
            ArchiveFormat::Tar(c) => Arc::new(tar::TarBackend::open(local, c, limits, cancel)?),
            ArchiveFormat::Compressed(c) => Arc::new(single::SingleBackend::open(
                local, c, &name, limits, cancel,
            )?),
            ArchiveFormat::SevenZip | ArchiveFormat::Rar => {
                let Some(tool) = self.external_tool() else {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "reading 7z and rar archives needs 7-Zip (7zz, 7z or 7za) or bsdtar \
                         installed on PATH",
                    ));
                };
                Arc::new(external::ExternalBackend::open(
                    tool.clone(),
                    local,
                    limits,
                    cancel,
                )?)
            }
        })
    }

    /// The backend serving `loc` and the path inside it: the archive's
    /// (opened now if needed, blocking) or the SFTP connection's (which
    /// must have been made with [`connect_sftp`](Self::connect_sftp)).
    pub fn backend_at(&self, loc: &Location) -> io::Result<(Arc<dyn Backend>, VPath)> {
        match loc {
            Location::Archive { archive, inner } => {
                let backend = self.backend(archive, &AtomicBool::new(false))?;
                Ok((backend, inner.clone()))
            }
            Location::Sftp { host, path } => {
                let backend: Arc<dyn Backend> = self.sftp_backend(host)?;
                Ok((backend, path.clone()))
            }
            Location::Local(p) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not inside an archive", p.display()),
            )),
        }
    }

    /// The connection to `host`, if one was made.
    pub fn sftp_backend(&self, host: &SftpHost) -> io::Result<Arc<SftpBackend>> {
        lock(&self.inner.sftp).get(host).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                format!("not connected to {host}; open sftp://{host} first"),
            )
        })
    }

    /// Connects to the host of `url`, or reuses the connection to it,
    /// and returns the location to show: the URL's folder or the remote
    /// home. Blocking; may ask `prompter` questions.
    pub fn connect_sftp(
        &self,
        url: &sftp::SftpUrl,
        settings: &sftp::SshSettings,
        prompter: Arc<dyn sftp::Prompter>,
        cancel: &AtomicBool,
    ) -> io::Result<(Arc<SftpBackend>, Location)> {
        let host = sftp::resolve_host(url, settings);
        let existing = lock(&self.inner.sftp).get(&host).cloned();
        let (backend, path) = match existing {
            Some(b) => {
                let path = match &url.path {
                    Some(p) => p.clone(),
                    None => b.home(cancel)?,
                };
                (b, path)
            }
            None => {
                let (b, path) = sftp::connect(url, settings, prompter, cancel)?;
                let b = Arc::clone(lock(&self.inner.sftp).entry(b.host().clone()).or_insert(b));
                (b, path)
            }
        };
        let loc = Location::Sftp {
            host: backend.host().clone(),
            path,
        };
        Ok((backend, loc))
    }

    /// Closes every SFTP connection.
    pub fn disconnect_all(&self) {
        for (_, b) in lock(&self.inner.sftp).drain() {
            b.disconnect();
        }
    }

    /// The entries of the folder at `loc`.
    pub fn read_dir(&self, loc: &Location) -> io::Result<Vec<VfsEntry>> {
        if let Location::Local(dir) = loc {
            return local_read_dir(dir);
        }
        let (backend, inner) = self.backend_at(loc)?;
        backend.read_dir(&inner)
    }

    /// The entry at `loc` (links not followed).
    pub fn stat(&self, loc: &Location) -> io::Result<VfsEntry> {
        if let Location::Local(p) = loc {
            return local_stat(p);
        }
        let (backend, inner) = self.backend_at(loc)?;
        backend.stat(&inner)
    }

    /// A stream of the file at `loc`.
    pub fn open(&self, loc: &Location) -> io::Result<Box<dyn Read + Send>> {
        if let Location::Local(p) = loc {
            return Ok(Box::new(File::open(p)?));
        }
        let (backend, inner) = self.backend_at(loc)?;
        backend.open(&inner)
    }

    /// A local path holding the file at `loc`: the path itself when
    /// local, else a read-only copy in the temporary folder (made once and
    /// reused).
    /// The copy is bounded by [`Limits::max_total`]; `cancel` stops it and
    /// leaves no partial copy.
    pub fn materialize(&self, loc: &Location, cancel: &AtomicBool) -> io::Result<PathBuf> {
        self.materialize_capped(loc, None, cancel)
    }

    /// [`materialize`](Self::materialize), refusing files larger than
    /// `cap` bytes. Remote files are copied afresh on every call.
    pub fn materialize_capped(
        &self,
        loc: &Location,
        cap: Option<u64>,
        cancel: &AtomicBool,
    ) -> io::Result<PathBuf> {
        let (backend, inner) = match loc {
            Location::Local(p) => return Ok(p.clone()),
            Location::Archive { archive, inner } => {
                if let Some(path) = lock(&self.inner.files).get(loc)
                    && path.exists()
                {
                    return Ok(path.clone());
                }
                (self.backend(archive, cancel)?, inner)
            }
            Location::Sftp { host, path } => {
                let backend: Arc<dyn Backend> = self.sftp_backend(host)?;
                (backend, path)
            }
        };
        let remote = backend.as_sftp();
        let entry = match remote {
            Some(r) => r.lstat_c(inner, cancel)?,
            None => backend.stat(inner)?,
        };
        if let Some(cap) = cap
            && entry.size > cap
        {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!(
                    "{} is larger than the {} limit",
                    crate::view::format_size(entry.size),
                    crate::view::format_size(cap)
                ),
            ));
        }
        match &entry.kind {
            VfsKind::File => {}
            VfsKind::Symlink { target } => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("{inner} is a symbolic link to {target}; links are not followed here"),
                ));
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{inner} is not a file"),
                ));
            }
        }
        if entry.encrypted {
            return Err(encrypted_error(inner));
        }
        let dir = self.fresh_temp_dir()?;
        let name = inner.file_name().unwrap_or("entry");
        let target = dir.join(name);
        let part = dir.join(".part");
        let result = (|| {
            let reader: Box<dyn Read + Send + '_> = match remote {
                Some(r) => Box::new(r.open_c(inner, cancel)?),
                None => backend.open(inner)?,
            };
            let mut guarded = Guard::new(reader, None, self.inner.limits);
            let mut out = File::create(&part)?;
            copy_cancellable(&mut guarded, &mut out, cancel)?;
            out.flush()?;
            drop(out);
            if cfg!(unix) {
                let mut perms = fs::metadata(&part)?.permissions();
                perms.set_readonly(true);
                fs::set_permissions(&part, perms)?;
            }
            fs::rename(&part, &target)
        })();
        if let Err(err) = result {
            let _ = fs::remove_dir_all(&dir);
            return Err(err);
        }
        if remote.is_none() {
            lock(&self.inner.files).insert(loc.clone(), target.clone());
        }
        Ok(target)
    }

    /// A new empty folder inside the temporary folder.
    fn fresh_temp_dir(&self) -> io::Result<PathBuf> {
        let mut temp = lock(&self.inner.temp);
        if temp.is_none() {
            *temp = Some(tempfile::Builder::new().prefix("farm-vfs-").tempdir()?);
        }
        let base = temp
            .as_ref()
            .map(|t| t.path().to_path_buf())
            .unwrap_or_default();
        drop(temp);
        let n = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(n.to_string());
        fs::create_dir(&dir)?;
        Ok(dir)
    }

    /// The private temporary folder, if one was created.
    pub fn temp_dir(&self) -> Option<PathBuf> {
        lock(&self.inner.temp)
            .as_ref()
            .map(|t| t.path().to_path_buf())
    }

    /// Forgets every cached backend and removes the temporary folder.
    pub fn clear(&self) {
        lock(&self.inner.backends).clear();
        self.disconnect_all();
        lock(&self.inner.files).clear();
        if let Some(temp) = lock(&self.inner.temp).take() {
            let _ = temp.close();
        }
    }
}

/// The error for reading an encrypted entry.
pub(crate) fn encrypted_error(path: &VPath) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{path} is encrypted; encrypted entries cannot be read"),
    )
}

/// Copies `from` to `to` in 1 MiB chunks, stopping with a
/// [`cancelled_error`] when `cancel` is set. Returns the bytes copied.
pub fn copy_cancellable(
    from: &mut dyn Read,
    to: &mut dyn Write,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled_error());
        }
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&buf[..n])?;
        total += n as u64;
    }
}

fn local_stat(path: &Path) -> io::Result<VfsEntry> {
    let meta = fs::symlink_metadata(path)?;
    let ft = meta.file_type();
    let kind = if ft.is_dir() {
        VfsKind::Dir
    } else if ft.is_file() {
        VfsKind::File
    } else if ft.is_symlink() {
        VfsKind::Symlink {
            target: fs::read_link(path)
                .map(|t| t.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    } else {
        VfsKind::Other
    };
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let mode = None;
    Ok(VfsEntry {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size: if kind == VfsKind::File { meta.len() } else { 0 },
        kind,
        modified: meta.modified().ok(),
        mode,
        encrypted: false,
        link_to_dir: false,
    })
}

fn local_read_dir(dir: &Path) -> io::Result<Vec<VfsEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Ok(e) = local_stat(&entry.path()) {
            out.push(e);
        }
    }
    Ok(out)
}
