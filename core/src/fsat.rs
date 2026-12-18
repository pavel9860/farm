//! Directory-relative filesystem calls (`openat`, `fstatat`, `unlinkat`,
//! `fdopendir`) on unix.
//!
//! Every lookup goes through an open directory handle and names a single
//! entry in it, never a path, and nothing follows a symbolic link in the
//! last component. A directory that is replaced by a symbolic link after
//! it was examined therefore cannot redirect an operation outside the
//! tree being walked.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

/// What an entry is, without following symbolic links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File,
    /// Symbolic link, device, FIFO or socket.
    Other,
}

/// The parts of `struct stat` the callers use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    pub kind: Kind,
    pub size: u64,
    pub dev: u64,
    pub ino: u64,
    /// The whole `st_mode`, file type bits included.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

impl Stat {
    // Field types vary by platform (e.g. `st_dev` is `i32` on macOS), so
    // the casts are needed on some targets and no-ops on others.
    #[allow(clippy::unnecessary_cast)]
    fn from_raw(st: &libc::stat) -> Stat {
        let kind = match st.st_mode & libc::S_IFMT {
            libc::S_IFDIR => Kind::Dir,
            libc::S_IFREG => Kind::File,
            _ => Kind::Other,
        };
        Stat {
            kind,
            size: st.st_size as u64,
            dev: st.st_dev as u64,
            ino: st.st_ino as u64,
            mode: st.st_mode as u32,
            uid: st.st_uid as u32,
            gid: st.st_gid as u32,
        }
    }

    /// Whether the entry is a symbolic link.
    #[allow(clippy::unnecessary_cast)]
    pub fn is_symlink(&self) -> bool {
        self.mode & (libc::S_IFMT as u32) == libc::S_IFLNK as u32
    }
}

/// An open directory.
#[derive(Debug)]
pub(crate) struct Dir {
    fd: OwnedFd,
}

fn cstring(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file name contains a NUL byte"))
}

/// Checks that `name` is a single entry name.
fn entry_name(name: &OsStr) -> io::Result<CString> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a single directory entry name",
        ));
    }
    cstring(bytes)
}

fn check(ret: libc::c_int) -> io::Result<libc::c_int> {
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

const DIR_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;

impl Dir {
    /// Opens the directory at `path`, following symbolic links anywhere in
    /// it: the path is what the caller chose.
    pub fn open(path: &Path) -> io::Result<Dir> {
        let path = cstring(path.as_os_str().as_bytes())?;
        // SAFETY: `path` is a valid NUL-terminated string for the call.
        let fd = check(unsafe { libc::open(path.as_ptr(), DIR_FLAGS) })?;
        // SAFETY: `fd` was just returned by open and is owned by nobody else.
        Ok(Dir {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
        })
    }

    /// Opens the subdirectory `name`. Fails if `name` is a symbolic link
    /// or anything other than a directory.
    pub fn open_child(&self, name: &OsStr) -> io::Result<Dir> {
        let name = entry_name(name)?;
        let flags = DIR_FLAGS | libc::O_NOFOLLOW;
        // SAFETY: the descriptor is open and `name` is NUL-terminated.
        let fd = check(unsafe { libc::openat(self.fd.as_raw_fd(), name.as_ptr(), flags) })?;
        // SAFETY: `fd` was just returned by openat and is owned by nobody else.
        Ok(Dir {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
        })
    }

    /// Status of this directory itself.
    pub fn stat(&self) -> io::Result<Stat> {
        // SAFETY: all-zero bytes are a valid `struct stat`.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open and `st` is writable.
        check(unsafe { libc::fstat(self.fd.as_raw_fd(), &mut st) })?;
        Ok(Stat::from_raw(&st))
    }

    /// Status of the entry `name`, not following a symbolic link.
    pub fn stat_child(&self, name: &OsStr) -> io::Result<Stat> {
        let name = entry_name(name)?;
        // SAFETY: all-zero bytes are a valid `struct stat`.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open, `name` is NUL-terminated and
        // `st` is writable.
        check(unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })?;
        Ok(Stat::from_raw(&st))
    }

    /// Removes the non-directory entry `name` (a symbolic link itself,
    /// never its target).
    pub fn unlink_child(&self, name: &OsStr) -> io::Result<()> {
        let name = entry_name(name)?;
        // SAFETY: the descriptor is open and `name` is NUL-terminated.
        check(unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) }).map(drop)
    }

    /// Removes the empty subdirectory `name`.
    pub fn rmdir_child(&self, name: &OsStr) -> io::Result<()> {
        let name = entry_name(name)?;
        // SAFETY: the descriptor is open and `name` is NUL-terminated.
        check(unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) })
            .map(drop)
    }

    /// Sets the permission bits of the entry `name`, never through a
    /// symbolic link: a link fails with `Unsupported`.
    pub fn chmod_child(&self, name: &OsStr, mode: u32) -> io::Result<()> {
        let cname = entry_name(name)?;
        let mode = mode as libc::mode_t;
        // SAFETY: the descriptor is open and `cname` is NUL-terminated.
        let ret = unsafe {
            libc::fchmodat(
                self.fd.as_raw_fd(),
                cname.as_ptr(),
                mode,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        match check(ret) {
            Ok(_) => Ok(()),
            Err(e) if is_unsupported(&e) => {
                // Older C libraries cannot change a mode without following
                // links; change it through a descriptor opened without
                // following one instead.
                let st = self.stat_child(name)?;
                if st.is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "a symbolic link has no mode of its own",
                    ));
                }
                if st.kind == Kind::Other {
                    // Opening a device or FIFO can have side effects.
                    return Err(e);
                }
                let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
                // SAFETY: the descriptor is open and `cname` is NUL-terminated.
                let fd =
                    check(unsafe { libc::openat(self.fd.as_raw_fd(), cname.as_ptr(), flags) })?;
                // SAFETY: `fd` was just returned by openat and is owned by nobody else.
                let fd = unsafe { OwnedFd::from_raw_fd(fd) };
                // SAFETY: `fd` is open.
                check(unsafe { libc::fchmod(fd.as_raw_fd(), mode) }).map(drop)
            }
            Err(e) => Err(e),
        }
    }

    /// Changes the owner and/or group of the entry `name` itself (a
    /// symbolic link, not its target).
    pub fn chown_child(&self, name: &OsStr, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
        let cname = entry_name(name)?;
        // `-1` (all bits set) leaves an id unchanged.
        let uid = uid.map_or(libc::uid_t::MAX, |u| u as libc::uid_t);
        let gid = gid.map_or(libc::gid_t::MAX, |g| g as libc::gid_t);
        // SAFETY: the descriptor is open and `cname` is NUL-terminated.
        check(unsafe {
            libc::fchownat(
                self.fd.as_raw_fd(),
                cname.as_ptr(),
                uid,
                gid,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })
        .map(drop)
    }

    /// Sets the modification time of the entry `name` itself, keeping its
    /// access time.
    pub fn set_mtime_child(&self, name: &OsStr, mtime: std::time::SystemTime) -> io::Result<()> {
        let cname = entry_name(name)?;
        let (secs, nanos) = match mtime.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => (
                i64::try_from(d.as_secs()).map_err(io::Error::other)?,
                d.subsec_nanos(),
            ),
            Err(e) => {
                let d = e.duration();
                let secs = i64::try_from(d.as_secs()).map_err(io::Error::other)?;
                match d.subsec_nanos() {
                    0 => (-secs, 0),
                    n => (-secs - 1, 1_000_000_000 - n),
                }
            }
        };
        // SAFETY: all-zero bytes are a valid `timespec`.
        let mut times: [libc::timespec; 2] = unsafe { std::mem::zeroed() };
        times[0].tv_nsec = libc::UTIME_OMIT;
        times[1].tv_sec = secs as _;
        times[1].tv_nsec = nanos as _;
        // SAFETY: the descriptor is open, `cname` is NUL-terminated and
        // `times` holds two timespecs.
        check(unsafe {
            libc::utimensat(
                self.fd.as_raw_fd(),
                cname.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })
        .map(drop)
    }

    /// Whether the entry `name` is the root of a mounted filesystem (bind
    /// mounts included), where the system can tell; `None` where it
    /// cannot (non-Linux systems, kernels before 5.8).
    pub fn is_mount_root_child(&self, name: &OsStr) -> Option<bool> {
        #[cfg(target_os = "linux")]
        {
            let cname = entry_name(name).ok()?;
            // SAFETY: all-zero bytes are a valid `struct statx`.
            let mut stx: libc::statx = unsafe { std::mem::zeroed() };
            // SAFETY: the descriptor is open, `cname` is NUL-terminated and
            // `stx` is writable; the raw syscall avoids needing the C
            // library's wrapper.
            let ret = unsafe {
                libc::syscall(
                    libc::SYS_statx,
                    self.fd.as_raw_fd(),
                    cname.as_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                    0u32,
                    &mut stx as *mut libc::statx,
                )
            };
            let bit = libc::STATX_ATTR_MOUNT_ROOT as u64;
            (ret == 0 && stx.stx_attributes_mask & bit != 0)
                .then_some(stx.stx_attributes & bit != 0)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            None
        }
    }

    /// Names of the entries, without `.` and `..`, sorted.
    pub fn read_names(&self) -> io::Result<Vec<OsString>> {
        // fdopendir takes ownership of its descriptor, so give it a copy.
        // SAFETY: the descriptor is open; F_DUPFD_CLOEXEC returns a new one.
        let dup = check(unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })?;
        // SAFETY: `dup` is an open directory descriptor owned by nobody else.
        let stream = unsafe { libc::fdopendir(dup) };
        if stream.is_null() {
            let err = io::Error::last_os_error();
            // SAFETY: fdopendir failed, so `dup` is still ours to close.
            unsafe { libc::close(dup) };
            return Err(err);
        }
        let stream = DirStream(stream);
        // A copied descriptor shares its read position, which an earlier
        // listing may have left at the end.
        // SAFETY: `stream.0` is a valid open stream.
        unsafe { libc::rewinddir(stream.0) };
        let mut names = Vec::new();
        loop {
            errno::clear();
            // SAFETY: `stream.0` is a valid open stream.
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                if let Some(err) = errno::take() {
                    return Err(err);
                }
                break;
            }
            // SAFETY: readdir returned a valid entry whose `d_name` is
            // NUL-terminated; it stays valid until the next readdir call.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name.to_vec()));
            }
        }
        names.sort_unstable();
        Ok(names)
    }
}

fn is_unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(code) if code == libc::EOPNOTSUPP || code == libc::ENOTSUP || code == libc::ENOSYS)
}

/// Owns a `DIR*` and closes it on drop.
struct DirStream(*mut libc::DIR);

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: the stream is valid and closed exactly once.
        unsafe { libc::closedir(self.0) };
    }
}

/// Distinguishing the end of a directory from a read error needs `errno`
/// cleared before `readdir`. Where this module does not know how to reach
/// `errno`, a failed read looks like the end of the directory; removing
/// the directory then fails as not empty, so nothing is lost.
mod errno {
    use std::io;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn location() -> Option<*mut libc::c_int> {
        // SAFETY: always returns the calling thread's errno.
        Some(unsafe { libc::__errno_location() })
    }

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly"
    ))]
    fn location() -> Option<*mut libc::c_int> {
        // SAFETY: always returns the calling thread's errno.
        Some(unsafe { libc::__error() })
    }

    #[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
    fn location() -> Option<*mut libc::c_int> {
        // SAFETY: always returns the calling thread's errno.
        Some(unsafe { libc::__errno() })
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    fn location() -> Option<*mut libc::c_int> {
        None
    }

    pub(super) fn clear() {
        if let Some(ptr) = location() {
            // SAFETY: the pointer is the calling thread's errno.
            unsafe { *ptr = 0 };
        }
    }

    pub(super) fn take() -> Option<io::Error> {
        // SAFETY: the pointer is the calling thread's errno.
        let value = unsafe { *location()? };
        (value != 0).then(|| io::Error::from_raw_os_error(value))
    }
}
