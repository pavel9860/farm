//! User and group names through the system databases (`getpwnam_r` and
//! friends), which may consult NSS services and so belong off the UI
//! thread.

use std::ffi::{CStr, CString, c_char, c_int};
use std::io;
use std::mem::MaybeUninit;

/// Largest buffer offered to the lookup functions.
const MAX_BUF: usize = 1 << 20;

/// Runs a reentrant lookup with a growing buffer. `call` gets the record
/// pointer, the buffer and the result pointer and returns the C error
/// code; `extract` reads the found record.
fn lookup<R, T>(
    mut call: impl FnMut(*mut R, *mut c_char, usize, *mut *mut R) -> c_int,
    extract: impl FnOnce(&R) -> T,
) -> Option<T> {
    let mut buf: Vec<c_char> = vec![0; 1024];
    loop {
        let mut record = MaybeUninit::<R>::uninit();
        let mut result: *mut R = std::ptr::null_mut();
        let rc = call(
            record.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        );
        if rc == libc::ERANGE && buf.len() < MAX_BUF {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() {
            return None;
        }
        // SAFETY: a zero return with a non-null result means the function
        // filled `record`; its string fields point into `buf`, which is
        // alive for the duration of `extract`.
        return Some(extract(unsafe { record.assume_init_ref() }));
    }
}

/// A name field of a found record; empty if it is null.
fn c_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: non-null name fields of a found record are NUL-terminated
    // strings inside the lookup buffer, which outlives this call.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn not_found(what: &str, name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no such {what}: {name}"))
}

/// A user id from a decimal number or a user name.
pub fn user_id(name: &str) -> io::Result<u32> {
    let name = name.trim();
    if let Ok(id) = name.parse() {
        return Ok(id);
    }
    let cname = CString::new(name).map_err(|_| not_found("user", name))?;
    lookup(
        // SAFETY: all pointers are valid for the call; `len` is the
        // buffer's length.
        |rec, buf, len, res| unsafe { libc::getpwnam_r(cname.as_ptr(), rec, buf, len, res) },
        |pw: &libc::passwd| pw.pw_uid,
    )
    .ok_or_else(|| not_found("user", name))
}

/// A group id from a decimal number or a group name.
pub fn group_id(name: &str) -> io::Result<u32> {
    let name = name.trim();
    if let Ok(id) = name.parse() {
        return Ok(id);
    }
    let cname = CString::new(name).map_err(|_| not_found("group", name))?;
    lookup(
        // SAFETY: as in `user_id`.
        |rec, buf, len, res| unsafe { libc::getgrnam_r(cname.as_ptr(), rec, buf, len, res) },
        |gr: &libc::group| gr.gr_gid,
    )
    .ok_or_else(|| not_found("group", name))
}

/// The name of user `uid`, if the user database has one.
pub fn user_name(uid: u32) -> Option<String> {
    lookup(
        // SAFETY: as in `user_id`.
        |rec, buf, len, res| unsafe { libc::getpwuid_r(uid, rec, buf, len, res) },
        |pw: &libc::passwd| c_string(pw.pw_name),
    )
}

/// The name of group `gid`, if the group database has one.
pub fn group_name(gid: u32) -> Option<String> {
    lookup(
        // SAFETY: as in `user_id`.
        |rec, buf, len, res| unsafe { libc::getgrgid_r(gid, rec, buf, len, res) },
        |gr: &libc::group| c_string(gr.gr_name),
    )
}
