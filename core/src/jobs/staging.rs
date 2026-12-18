//! Writing a destination entry safely: hidden temporary files renamed
//! into place without replacing anything unasked.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A hidden temporary file that is removed on drop unless persisted.
pub(crate) struct TempFile {
    pub path: PathBuf,
    /// The file exists and belongs to this job.
    pub armed: bool,
}

impl TempFile {
    pub fn in_dir(dir: &Path) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(".farm-part-{}-{seq}", std::process::id());
        TempFile {
            path: dir.join(name),
            armed: false,
        }
    }

    pub fn create(&mut self) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&self.path)?;
        self.armed = true;
        Ok(file)
    }

    pub fn persist(mut self, target: &Path, overwrite: bool) -> io::Result<()> {
        rename_no_clobber(&self.path, target, overwrite)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Renames `from` to `to`, refusing to replace an existing `to` unless
/// `overwrite` (atomically where the platform allows, see
/// [`crate::fileops::rename_noreplace`]).
pub(crate) fn rename_no_clobber(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    if overwrite {
        return fs::rename(from, to);
    }
    crate::fileops::rename_noreplace(from, to).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} appeared during the operation", to.display()),
            )
        } else {
            e
        }
    })
}

pub(crate) fn is_cross_device(err: &io::Error) -> bool {
    #[cfg(unix)]
    if err.raw_os_error() == Some(libc::EXDEV) {
        return true;
    }
    err.kind() == io::ErrorKind::CrossesDevices
}

#[cfg(unix)]
pub(crate) fn make_symlink(target: &Path, _src: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
pub(crate) fn make_symlink(target: &Path, src: &Path, link: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
    // `src` is an existing link when copying one; when extracting from an
    // archive it does not exist, so look at what the target resolves to.
    let is_dir_link = match fs::symlink_metadata(src) {
        Ok(m) => m.file_type().is_symlink_dir(),
        Err(_) => link
            .parent()
            .is_some_and(|p| fs::metadata(p.join(target)).is_ok_and(|m| m.is_dir())),
    };
    if is_dir_link {
        symlink_dir(target, link)
    } else {
        symlink_file(target, link)
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn make_symlink(_: &Path, _: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symbolic links are not supported on this platform",
    ))
}

/// Opens a local file for reading without following a symbolic link
/// that replaced it since it was listed (and without blocking on a FIFO).
pub(crate) fn open_no_follow(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no longer a regular file",
        ));
    }
    Ok(file)
}
