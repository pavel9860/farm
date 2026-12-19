//! The write side of [`SftpBackend`]: temp files, attributes, renames,
//! removal and folder creation.

use super::*;

impl SftpBackend {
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
