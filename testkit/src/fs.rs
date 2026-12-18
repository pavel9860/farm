//! The SFTP request handler: a folder on disk served as `/`.

use crate::Controls;
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, Status,
    StatusCode, Version,
};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, UNIX_EPOCH};

enum Open {
    File(fs::File),
    Dir(Option<Vec<File>>),
}

/// Optional server behaviour.
#[derive(Clone, Copy)]
pub(crate) struct Features {
    pub posix_rename: bool,
    pub hardlink: bool,
    pub clobbering_rename: bool,
}

pub(crate) struct FsHandler {
    root: PathBuf,
    features: Features,
    delay: Duration,
    controls: Arc<Controls>,
    handles: HashMap<Vec<u8>, Open>,
    next: u64,
}

fn status(id: u32, code: StatusCode) -> Status {
    Status {
        id,
        status_code: code,
        error_message: code.to_string(),
        language_tag: "en-US".into(),
    }
}

fn io_code(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn attrs_of(meta: &fs::Metadata) -> FileAttributes {
    FileAttributes::from(meta)
}

fn read_string(data: &[u8], at: &mut usize) -> Option<String> {
    let len = u32::from_be_bytes(data.get(*at..*at + 4)?.try_into().ok()?) as usize;
    *at += 4;
    let s = data.get(*at..*at + len)?;
    *at += len;
    String::from_utf8(s.to_vec()).ok()
}

impl FsHandler {
    pub(crate) fn new(
        root: PathBuf,
        features: Features,
        delay: Duration,
        controls: Arc<Controls>,
    ) -> FsHandler {
        FsHandler {
            root,
            features,
            delay,
            controls,
            handles: HashMap::new(),
            next: 0,
        }
    }

    /// The local path for a remote one; `..` cannot climb above the root.
    fn local(&self, remote: &str) -> PathBuf {
        let mut out = self.root.clone();
        let mut depth = 0usize;
        for c in Path::new(remote).components() {
            match c {
                Component::Normal(n) => {
                    out.push(n);
                    depth += 1;
                }
                Component::ParentDir if depth > 0 => {
                    out.pop();
                    depth -= 1;
                }
                _ => {}
            }
        }
        out
    }

    fn handle(&mut self, open: Open) -> SftpHandle {
        self.next += 1;
        let h = format!("h{}", self.next);
        self.handles.insert(h.clone().into_bytes(), open);
        SftpHandle::from(h)
    }

    /// Creates the file a test asked to appear before a rename.
    fn race(&self) {
        let pending = self.controls.race_create.lock().unwrap().take();
        if let Some((path, data)) = pending {
            fs::write(self.local(&path), data).unwrap();
        }
    }

    async fn pace(&self) {
        while self.controls.stall.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
    }
}

impl russh_sftp::server::Handler for FsHandler {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut v = Version::new();
        if self.features.posix_rename {
            v.extensions
                .insert("posix-rename@openssh.com".into(), "1".into());
        }
        if self.features.hardlink {
            v.extensions
                .insert("hardlink@openssh.com".into(), "1".into());
        }
        Ok(v)
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let local = self.local(&path);
        let rel = local.strip_prefix(&self.root).unwrap_or(Path::new(""));
        let shown = format!("/{}", rel.to_string_lossy());
        Ok(Name {
            id,
            files: vec![File::dummy(shown)],
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let m = fs::metadata(self.local(&path)).map_err(|e| io_code(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&m),
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let m = fs::symlink_metadata(self.local(&path)).map_err(|e| io_code(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&m),
        })
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        match self.handles.get(handle.as_bytes()) {
            Some(Open::File(f)) => {
                let m = f.metadata().map_err(|e| io_code(&e))?;
                Ok(Attrs {
                    id,
                    attrs: attrs_of(&m),
                })
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let dir = self.local(&path);
        let mut files = Vec::new();
        for e in fs::read_dir(&dir).map_err(|e| io_code(&e))? {
            let e = e.map_err(|e| io_code(&e))?;
            if let Ok(m) = fs::symlink_metadata(e.path()) {
                files.push(File::new(
                    e.file_name().to_string_lossy().into_owned(),
                    attrs_of(&m),
                ));
            }
        }
        let handle = self.handle(Open::Dir(Some(files)));
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        while self.controls.stall_lists.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        match self.handles.get_mut(handle.as_bytes()) {
            Some(Open::Dir(slot)) => match slot.take() {
                Some(files) => Ok(Name { id, files }),
                None => Err(StatusCode::Eof),
            },
            _ => Err(StatusCode::Failure),
        }
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        #[cfg_attr(not(unix), allow(unused_variables))] attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.local(&filename);
        let mut o = fs::OpenOptions::new();
        o.read(pflags.contains(OpenFlags::READ));
        o.write(pflags.contains(OpenFlags::WRITE));
        o.append(pflags.contains(OpenFlags::APPEND));
        if pflags.contains(OpenFlags::CREATE) {
            if pflags.contains(OpenFlags::EXCLUDE) {
                o.create_new(true);
            } else {
                o.create(true);
            }
        }
        o.truncate(pflags.contains(OpenFlags::TRUNCATE));
        #[cfg(unix)]
        if let Some(mode) = attrs.permissions {
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, mode & 0o7777);
        }
        let f = o.open(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                StatusCode::Failure
            } else {
                io_code(&e)
            }
        })?;
        let handle = self.handle(Open::File(f));
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        match self.handles.remove(handle.as_bytes()) {
            Some(_) => Ok(status(id, StatusCode::Ok)),
            None => Err(StatusCode::Failure),
        }
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.pace().await;
        let Some(Open::File(f)) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        f.seek(SeekFrom::Start(offset)).map_err(|e| io_code(&e))?;
        let mut buf = vec![0u8; len.min(256 * 1024) as usize];
        let n = f.read(&mut buf).map_err(|e| io_code(&e))?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        self.pace().await;
        let Some(Open::File(f)) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        f.seek(SeekFrom::Start(offset)).map_err(|e| io_code(&e))?;
        f.write_all(&data).map_err(|e| io_code(&e))?;
        Ok(status(id, StatusCode::Ok))
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let p = self.local(&path);
        #[cfg(unix)]
        if let Some(mode) = attrs.permissions {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(mode & 0o7777))
                .map_err(|e| io_code(&e))?;
        }
        if let Some(t) = attrs.mtime {
            let when = UNIX_EPOCH + Duration::from_secs(u64::from(t));
            let f = fs::File::options()
                .write(true)
                .open(&p)
                .or_else(|_| fs::File::open(&p))
                .map_err(|e| io_code(&e))?;
            f.set_modified(when).map_err(|e| io_code(&e))?;
        }
        Ok(status(id, StatusCode::Ok))
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        let p = self.local(&filename);
        let m = fs::symlink_metadata(&p).map_err(|e| io_code(&e))?;
        if m.is_dir() {
            return Err(StatusCode::Failure);
        }
        fs::remove_file(&p).map_err(|e| io_code(&e))?;
        Ok(status(id, StatusCode::Ok))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        fs::create_dir(self.local(&path)).map_err(|e| io_code(&e))?;
        Ok(status(id, StatusCode::Ok))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        fs::remove_dir(self.local(&path)).map_err(|e| io_code(&e))?;
        Ok(status(id, StatusCode::Ok))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        self.race();
        let (from, to) = (self.local(&oldpath), self.local(&newpath));
        if !self.features.clobbering_rename && fs::symlink_metadata(&to).is_ok() {
            return Err(StatusCode::Failure);
        }
        fs::rename(from, to).map_err(|e| io_code(&e))?;
        Ok(status(id, StatusCode::Ok))
    }

    async fn readlink(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let t = fs::read_link(self.local(&path)).map_err(|e| io_code(&e))?;
        Ok(Name {
            id,
            files: vec![File::dummy(t.to_string_lossy().into_owned())],
        })
    }

    async fn symlink(
        &mut self,
        id: u32,
        linkpath: String,
        targetpath: String,
    ) -> Result<Status, Self::Error> {
        #[cfg(unix)]
        std::os::unix::fs::symlink(targetpath, self.local(&linkpath)).map_err(|e| io_code(&e))?;
        #[cfg(not(unix))]
        let _ = (linkpath, targetpath);
        Ok(status(id, StatusCode::Ok))
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request == "hardlink@openssh.com" && self.features.hardlink {
            let mut at = 0;
            let (Some(old), Some(new)) = (read_string(&data, &mut at), read_string(&data, &mut at))
            else {
                return Err(StatusCode::BadMessage);
            };
            self.race();
            fs::hard_link(self.local(&old), self.local(&new)).map_err(|e| io_code(&e))?;
            return Ok(Packet::Status(status(id, StatusCode::Ok)));
        }
        if request == "posix-rename@openssh.com" && self.features.posix_rename {
            let mut at = 0;
            let (Some(old), Some(new)) = (read_string(&data, &mut at), read_string(&data, &mut at))
            else {
                return Err(StatusCode::BadMessage);
            };
            fs::rename(self.local(&old), self.local(&new)).map_err(|e| io_code(&e))?;
            return Ok(Packet::Status(status(id, StatusCode::Ok)));
        }
        Err(StatusCode::OpUnsupported)
    }
}
