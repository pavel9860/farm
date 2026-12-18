//! [`SftpBackend`]: the synchronous face of one SFTP connection.

use super::connect::{self, AuthMemo, Conn, Target};
use super::io::{RemoteReader, RemoteWriter, entry, io_error, is_dead, secs_of};
use super::{Prompter, SftpHost, SshSettings, remote_path, rt};
use crate::vfs::{Backend, VPath, VfsEntry, is_cancelled, limit_error, not_loaded_error};
use russh::keys::PublicKey;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io::{self, Read};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Shared {
    target: Target,
    settings: SshSettings,
    prompter: Arc<dyn Prompter>,
    key: PublicKey,
    memo: Mutex<AuthMemo>,
    conn: Mutex<Option<Arc<Conn>>>,
    reconnecting: Mutex<()>,
    cache: Mutex<HashMap<VPath, Vec<VfsEntry>>>,
    hidden: Mutex<Vec<(String, String)>>,
    reconnects: AtomicU64,
}

/// One SFTP connection, reconnected on demand. Cheap to share; every
/// method blocks the calling thread (never call it on the UI thread) for
/// at most the operation timeout, and the `*_c` variants also stop when
/// their cancel flag is set.
pub struct SftpBackend {
    shared: Arc<Shared>,
}

impl fmt::Debug for SftpBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SftpBackend")
            .field("host", &self.shared.target.host)
            .finish_non_exhaustive()
    }
}

static NEVER: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);

impl SftpBackend {
    pub(crate) fn new(
        target: Target,
        settings: SshSettings,
        prompter: Arc<dyn Prompter>,
        key: PublicKey,
        memo: AuthMemo,
        conn: Conn,
    ) -> SftpBackend {
        SftpBackend {
            shared: Arc::new(Shared {
                target,
                settings,
                prompter,
                key,
                memo: Mutex::new(memo),
                conn: Mutex::new(Some(Arc::new(conn))),
                reconnecting: Mutex::new(()),
                cache: Mutex::new(HashMap::new()),
                hidden: Mutex::new(Vec::new()),
                reconnects: AtomicU64::new(0),
            }),
        }
    }

    /// The account this connection is for.
    pub fn host(&self) -> &SftpHost {
        &self.shared.target.host
    }

    /// The host key accepted for this connection.
    pub fn host_key(&self) -> &PublicKey {
        &self.shared.key
    }

    /// How many times the connection was reopened after dropping.
    pub fn reconnects(&self) -> u64 {
        self.shared.reconnects.load(Ordering::Relaxed)
    }

    /// Whether the connection is currently open.
    pub fn is_connected(&self) -> bool {
        lock(&self.shared.conn)
            .as_ref()
            .is_some_and(|c| !c.handle.is_closed())
    }

    /// Closes the connection (it reopens on the next call).
    pub fn disconnect(&self) {
        if let Some(c) = lock(&self.shared.conn).take() {
            rt::spawn_detached(async move { drop(c) });
        }
    }

    /// The open connection, reconnecting (and maybe asking for a password
    /// again) when it dropped.
    fn conn(&self, cancel: &AtomicBool) -> io::Result<Arc<Conn>> {
        if let Some(c) = lock(&self.shared.conn).as_ref()
            && !c.handle.is_closed()
        {
            return Ok(Arc::clone(c));
        }
        let _one = lock(&self.shared.reconnecting);
        if let Some(c) = lock(&self.shared.conn).as_ref()
            && !c.handle.is_closed()
        {
            return Ok(Arc::clone(c));
        }
        self.disconnect();
        let memo = lock(&self.shared.memo).clone();
        let (conn, _, memo) = connect::open(
            &self.shared.target,
            &self.shared.settings,
            &*self.shared.prompter,
            Some(&self.shared.key),
            Some(&memo),
            cancel,
        )
        .map_err(|e| {
            if is_cancelled(&e) {
                e
            } else {
                io::Error::new(
                    e.kind(),
                    format!(
                        "lost the connection to {}; reconnecting failed: {e}",
                        self.host()
                    ),
                )
            }
        })?;
        let conn = Arc::new(conn);
        *lock(&self.shared.memo) = memo;
        *lock(&self.shared.conn) = Some(Arc::clone(&conn));
        self.shared.reconnects.fetch_add(1, Ordering::Relaxed);
        Ok(conn)
    }

    fn forget(&self, dead: &Arc<Conn>) {
        let mut slot = lock(&self.shared.conn);
        if slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, dead)) {
            let c = slot.take();
            rt::spawn_detached(async move { drop(c) });
        }
    }

    /// Runs `f` on the session. A dead connection is dropped; reads
    /// (`retry`) are then tried once more on a new one.
    fn run<T, F, Fut>(&self, what: &str, cancel: &AtomicBool, retry: bool, f: F) -> io::Result<T>
    where
        T: Send + 'static,
        F: Fn(Arc<SftpSession>) -> Fut,
        Fut: Future<Output = Result<T, SftpError>> + Send + 'static,
    {
        let mut tries = if retry { 2 } else { 1 };
        loop {
            tries -= 1;
            let conn = self.conn(cancel)?;
            let result = rt::call(
                what,
                f(Arc::clone(&conn.sftp)),
                self.shared.settings.op_timeout,
                cancel,
            )
            .and_then(|r| r.map_err(io_error));
            match result {
                Err(e) if !is_cancelled(&e) && (is_dead(&e) || conn.handle.is_closed()) => {
                    self.forget(&conn);
                    if tries == 0 {
                        return Err(io::Error::new(e.kind(), format!("{what}: {e}")));
                    }
                }
                other => return other,
            }
        }
    }

    /// The remote home folder (where `.` resolves).
    pub fn home(&self, cancel: &AtomicBool) -> io::Result<VPath> {
        let p = self.run("resolving the home folder", cancel, true, |s| async move {
            s.canonicalize(".").await
        })?;
        let text = p;
        VPath::parse(&text).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the server reported an unusable home folder {text:?}"),
            )
        })
    }

    /// Lists folder `dir` from the server and caches the result.
    pub fn list_c(&self, dir: &VPath, cancel: &AtomicBool) -> io::Result<Vec<VfsEntry>> {
        let base = remote_path(dir);
        let raw = self.run(&format!("listing {base}"), cancel, true, |s| {
            let base = base.clone();
            async move {
                let mut out = Vec::new();
                for e in s.read_dir(base.clone()).await? {
                    let attrs = e.metadata();
                    let name = e.file_name();
                    let mut target = None;
                    let mut to_dir = false;
                    if attrs.file_type().is_symlink() {
                        let full = e.path();
                        target = s.read_link(full.clone()).await.ok();
                        to_dir = s.metadata(full).await.is_ok_and(|m| m.file_type().is_dir());
                    }
                    out.push((name, attrs, target, to_dir));
                }
                Ok(out)
            }
        })?;
        let mut entries = Vec::with_capacity(raw.len());
        let mut hidden = Vec::new();
        for (name, attrs, target, to_dir) in raw {
            if dir.join(&name).is_some() {
                entries.push(entry(name, &attrs, target, to_dir));
            } else {
                hidden.push((name, "the name cannot be shown by farm".into()));
            }
        }
        *lock(&self.shared.hidden) = hidden;
        lock(&self.shared.cache).insert(dir.clone(), entries.clone());
        Ok(entries)
    }

    /// `path` and everything below it, parents first, links not followed;
    /// stops when `cancel` is set and with a limit error after `max`
    /// entries (a server can describe an endless tree).
    pub fn walk_c(
        &self,
        path: &VPath,
        max: usize,
        cancel: &AtomicBool,
    ) -> io::Result<Vec<(VPath, VfsEntry)>> {
        let mut out = vec![(path.clone(), self.lstat_c(path, cancel)?)];
        let mut at = 0;
        while at < out.len() {
            if out[at].1.is_dir() {
                let dir = out[at].0.clone();
                for e in self.list_c(&dir, cancel)? {
                    if out.len() >= max {
                        return Err(limit_error(format!(
                            "{} has more than {max} entries",
                            remote_path(path)
                        )));
                    }
                    if let Some(child) = dir.join(&e.name) {
                        out.push((child, e));
                    }
                }
            }
            at += 1;
        }
        Ok(out)
    }

    /// The cached listing of `dir`, if it was listed.
    pub fn cached(&self, dir: &VPath) -> Option<Vec<VfsEntry>> {
        lock(&self.shared.cache).get(dir).cloned()
    }

    /// Forgets the cached listing of `dir`.
    pub fn invalidate(&self, dir: &VPath) {
        lock(&self.shared.cache).remove(dir);
    }

    fn stat_impl(&self, path: &VPath, follow: bool, cancel: &AtomicBool) -> io::Result<VfsEntry> {
        let p = remote_path(path);
        let (attrs, target) = self.run(&format!("reading {p}"), cancel, true, |s| {
            let p = p.clone();
            async move {
                let attrs = if follow {
                    s.metadata(p.clone()).await?
                } else {
                    s.symlink_metadata(p.clone()).await?
                };
                let target = if attrs.file_type().is_symlink() {
                    s.read_link(p).await.ok()
                } else {
                    None
                };
                Ok((attrs, target))
            }
        })?;
        let name = path.file_name().unwrap_or_default().to_owned();
        Ok(entry(name, &attrs, target, false))
    }

    /// The entry at `path`, links not followed.
    pub fn lstat_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<VfsEntry> {
        self.stat_impl(path, false, cancel)
    }

    /// The entry at `path`, links followed.
    pub fn stat_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<VfsEntry> {
        self.stat_impl(path, true, cancel)
    }

    /// Whether something exists at `path` (links not followed).
    pub fn exists_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<Option<VfsEntry>> {
        match self.lstat_c(path, cancel) {
            Ok(e) => Ok(Some(e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A stream of the file at `path`; reads stop when `cancel` is set.
    pub fn open_c<C: Deref<Target = AtomicBool>>(
        &self,
        path: &VPath,
        cancel: C,
    ) -> io::Result<RemoteReader<C>> {
        let p = remote_path(path);
        let file = self.run(&format!("opening {p}"), &cancel, true, |s| {
            let p = p.clone();
            async move { s.open(p).await }
        })?;
        Ok(RemoteReader {
            file: Some(file),
            what: format!("reading {p}"),
            timeout: self.shared.settings.op_timeout,
            cancel,
        })
    }

    /// Creates a new hidden temporary file in folder `dir` (never
    /// replacing anything) and returns its path and a writer.
    pub fn create_temp_c(
        &self,
        dir: &VPath,
        cancel: Arc<AtomicBool>,
    ) -> io::Result<(VPath, RemoteWriter)> {
        let name = format!(
            ".farm-part-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let path = dir
            .join(&name)
            .ok_or_else(|| io::Error::other("cannot name a temporary file"))?;
        let p = remote_path(&path);
        let file = self.run(&format!("creating {p}"), &cancel, false, |s| {
            let p = p.clone();
            async move {
                let attrs = FileAttributes {
                    permissions: Some(0o600),
                    ..FileAttributes::empty()
                };
                s.open_with_flags_and_attributes(
                    p,
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    attrs,
                )
                .await
            }
        })?;
        Ok((
            path,
            RemoteWriter {
                file: Some(file),
                what: format!("writing {p}"),
                timeout: self.shared.settings.op_timeout,
                cancel,
            },
        ))
    }

    /// Sets the modification time and permission bits of `path`.
    pub fn set_attrs_c(
        &self,
        path: &VPath,
        modified: Option<SystemTime>,
        mode: Option<u32>,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let p = remote_path(path);
        let t = modified.map(secs_of);
        self.run(&format!("setting attributes of {p}"), cancel, false, |s| {
            let p = p.clone();
            async move {
                let attrs = FileAttributes {
                    permissions: mode.map(|m| m & 0o7777),
                    atime: t,
                    mtime: t,
                    ..FileAttributes::empty()
                };
                s.set_metadata(p, attrs).await
            }
        })
    }

    /// Renames `from` to `to`, refusing when `to` exists. With the
    /// hardlink@openssh.com extension this is atomic: `to` is made a hard
    /// link of `from` (which fails if `to` exists) and `from` is removed.
    /// Without it, or where links cannot be made (folders, file systems
    /// without hard links), the check and the rename are two requests,
    /// and the rename relies on the server refusing an existing target
    /// (OpenSSH's does; servers using POSIX rename replace it).
    pub fn rename_noreplace_c(
        &self,
        from: &VPath,
        to: &VPath,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let exists = || {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", remote_path(to)),
            )
        };
        let (f, t) = (remote_path(from), remote_path(to));
        let linked = self.run(&format!("linking {f}"), cancel, false, |s| {
            let (f, t) = (f.clone(), t.clone());
            async move { s.hardlink(f, t).await }
        });
        match linked {
            Ok(true) => {
                return self.remove_file_c(from, cancel).map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!("{t} is in place, but {f} could not be removed: {e}"),
                    )
                });
            }
            Ok(false) => {}
            Err(e) if is_cancelled(&e) => return Err(e),
            Err(e) => {
                if self.exists_c(to, cancel)?.is_some() {
                    return Err(exists());
                }
                if is_dead(&e) {
                    return Err(e);
                }
            }
        }
        if self.exists_c(to, cancel)?.is_some() {
            return Err(exists());
        }
        self.run(&format!("renaming {f}"), cancel, false, |s| {
            let (f, t) = (f.clone(), t.clone());
            async move { s.rename(f, t).await }
        })
    }

    /// Renames `from` to `to`, replacing `to`: atomically with the
    /// posix-rename extension when the server offers it, else by removing
    /// `to` first.
    pub fn rename_replace_c(
        &self,
        from: &VPath,
        to: &VPath,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let (f, t) = (remote_path(from), remote_path(to));
        let done = self.run(&format!("renaming {f}"), cancel, false, |s| {
            let (f, t) = (f.clone(), t.clone());
            async move { s.posix_rename(f, t).await }
        })?;
        if done {
            return Ok(());
        }
        match self.remove_file_c(to, cancel) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.run(&format!("renaming {f}"), cancel, false, |s| {
            let (f, t) = (f.clone(), t.clone());
            async move { s.rename(f, t).await }
        })
    }

    /// Removes a file or symbolic link.
    pub fn remove_file_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<()> {
        let p = remote_path(path);
        self.run(&format!("removing {p}"), cancel, false, |s| {
            let p = p.clone();
            async move { s.remove_file(p).await }
        })
    }

    /// Removes an empty folder.
    pub fn remove_dir_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<()> {
        let p = remote_path(path);
        self.run(&format!("removing {p}"), cancel, false, |s| {
            let p = p.clone();
            async move { s.remove_dir(p).await }
        })
    }

    /// Creates a folder.
    pub fn mkdir_c(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<()> {
        let p = remote_path(path);
        self.run(&format!("creating {p}"), cancel, false, |s| {
            let p = p.clone();
            async move { s.create_dir(p).await }
        })
    }
}

impl Backend for SftpBackend {
    fn format_name(&self) -> String {
        "sftp".into()
    }

    fn read_dir(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        self.list_c(path, &NEVER)
    }

    fn stat(&self, path: &VPath) -> io::Result<VfsEntry> {
        self.lstat_c(path, &NEVER)
    }

    fn open(&self, path: &VPath) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(
            self.open_c(path, Arc::new(AtomicBool::new(false)))?,
        ))
    }

    fn hidden(&self) -> Vec<(String, String)> {
        lock(&self.shared.hidden).clone()
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn read_dir_cached(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        self.cached(path).ok_or_else(not_loaded_error)
    }

    fn as_sftp(&self) -> Option<&SftpBackend> {
        Some(self)
    }
}
