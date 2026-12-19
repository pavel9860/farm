//! Local copies of files held in archives or on remote hosts.

use super::*;

impl Vfs {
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
    pub(super) fn fresh_temp_dir(&self) -> io::Result<PathBuf> {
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
}
