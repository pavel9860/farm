//! File names as bytes, for writing them to and reading them from text
//! files: exact on Unix, UTF-8 elsewhere.

use std::ffi::{OsStr, OsString};

/// The bytes of `name`; `None` if it is not representable (non-UTF-8 on
/// platforms other than Unix).
#[cfg(unix)]
pub(crate) fn bytes(name: &OsStr) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Some(name.as_bytes())
}

/// The bytes of `name`; `None` if it is not representable (non-UTF-8 on
/// platforms other than Unix).
#[cfg(not(unix))]
pub(crate) fn bytes(name: &OsStr) -> Option<&[u8]> {
    name.to_str().map(str::as_bytes)
}

/// The name spelled by `bytes`; `None` if it is not representable.
#[cfg(unix)]
pub(crate) fn name(bytes: &[u8]) -> Option<OsString> {
    use std::os::unix::ffi::OsStrExt;
    Some(OsStr::from_bytes(bytes).to_os_string())
}

/// The name spelled by `bytes`; `None` if it is not representable.
#[cfg(not(unix))]
pub(crate) fn name(bytes: &[u8]) -> Option<OsString> {
    std::str::from_utf8(bytes).ok().map(OsString::from)
}
