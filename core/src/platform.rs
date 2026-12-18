//! Platform conventions the rest of the core asks about: whether file
//! names compare without regard to case, and Windows path forms.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// Whether file names on this platform's usual filesystems compare
/// without regard to case: NTFS on Windows, APFS/HFS+ on macOS (in
/// their default, case-insensitive form). Linux filesystems are case
/// sensitive.
pub const NAMES_FOLD_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// The key under which `name` is matched against names on another side
/// (folder compare): the name itself, or its lowercase form where
/// [`NAMES_FOLD_CASE`]. Names that are not valid Unicode are never
/// folded.
pub fn name_key(name: &OsStr) -> OsString {
    fold_name(name, NAMES_FOLD_CASE)
}

/// `name` lowercased when `fold` is set and it is valid Unicode.
pub fn fold_name(name: &OsStr, fold: bool) -> OsString {
    match name.to_str() {
        Some(text) if fold => OsString::from(text.to_lowercase()),
        _ => name.to_os_string(),
    }
}

/// Device names Windows reserves in every folder (the superscript digits
/// count as digits there).
const RESERVED: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Whether a path component means the same with and without the `\\?\`
/// prefix: not empty, not `.`/`..`, no trailing dot or space, no
/// characters Win32 paths reject, not a reserved device name.
fn plain_component(c: &str) -> bool {
    if c.is_empty() || c == "." || c == ".." || c.ends_with(['.', ' ']) {
        return false;
    }
    if c.chars()
        .any(|ch| ch < ' ' || matches!(ch, '<' | '>' | ':' | '"' | '/' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = c.split('.').next().unwrap_or(c).trim_end();
    !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem))
}

/// The ordinary form of a Windows verbatim path (`\\?\C:\dir` becomes
/// `C:\dir`, `\\?\UNC\server\share\dir` becomes `\\server\share\dir`)
/// when it means the same thing, else `None`. The standard library adds
/// the prefix back by itself for paths over the old 260-character limit,
/// so the short form loses nothing; it is what users expect to see and
/// it compares equal to paths that never had the prefix.
pub fn simplify_verbatim(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (prefix, tail) = if let Some(unc) = rest.strip_prefix(r"UNC\") {
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next().filter(|s| plain_component(s))?;
        let share = parts.next().filter(|s| plain_component(s))?;
        (format!(r"\\{server}\{share}"), parts.next().unwrap_or(""))
    } else {
        let b = rest.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
            return None;
        }
        if b.len() > 2 && b[2] != b'\\' {
            return None;
        }
        (rest[..2].to_owned(), rest.get(3..).unwrap_or(""))
    };
    let tail = tail.strip_suffix('\\').unwrap_or(tail);
    if !tail.is_empty() && !tail.split('\\').all(plain_component) {
        return None;
    }
    Some(if tail.is_empty() {
        format!("{prefix}\\")
    } else {
        format!("{prefix}\\{tail}")
    })
}

/// [`std::fs::canonicalize`], without the `\\?\` prefix Windows puts on
/// its result where the plain form means the same.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    if cfg!(windows)
        && let Some(short) = canonical.to_str().and_then(simplify_verbatim)
    {
        return Ok(PathBuf::from(short));
    }
    Ok(canonical)
}

/// Opens `path` with its default application through `ShellExecuteW`, on
/// a thread of its own (the shell may take a while, and the name never
/// passes through `cmd.exe`, which would read `&` or `^` in it as
/// syntax). Fails only when the thread cannot be started; a failure to
/// open is not reported.
#[cfg(windows)]
pub fn shell_open(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    std::thread::Builder::new()
        .name("farm-open".into())
        .spawn(move || {
            use windows_sys::Win32::System::Com::{
                COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
            };
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            const SW_SHOWNORMAL: i32 = 1;
            let verb: Vec<u16> = "open\0".encode_utf16().collect();
            // SAFETY: initialises COM for this new thread, as the shell
            // expects of ShellExecute callers; the reserved pointer is null.
            unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                );
            }
            // SAFETY: `verb` and `wide` are NUL-terminated UTF-16 strings
            // that outlive the call; null window, parameters and directory
            // are allowed.
            unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                );
            }
        })
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_disk_paths_simplify() {
        let s = |p: &str| simplify_verbatim(p);
        assert_eq!(s(r"\\?\C:\Users\me").as_deref(), Some(r"C:\Users\me"));
        assert_eq!(s(r"\\?\C:\").as_deref(), Some(r"C:\"));
        assert_eq!(s(r"\\?\d:").as_deref(), Some(r"d:\"));
        assert_eq!(s(r"\\?\C:\a\b\").as_deref(), Some(r"C:\a\b"));
        assert_eq!(
            s(r"\\?\UNC\srv\share\dir").as_deref(),
            Some(r"\\srv\share\dir")
        );
        assert_eq!(s(r"\\?\UNC\srv\share").as_deref(), Some(r"\\srv\share\"));
    }

    #[test]
    fn verbatim_paths_that_mean_something_else_stay() {
        let s = |p: &str| simplify_verbatim(p);
        assert_eq!(s(r"C:\plain"), None);
        assert_eq!(s(r"\\?\C:\dir\name."), None, "trailing dot");
        assert_eq!(s(r"\\?\C:\dir\name "), None, "trailing space");
        assert_eq!(s(r"\\?\C:\dir\CON"), None, "device name");
        assert_eq!(s(r"\\?\C:\dir\nul.txt"), None, "device name with extension");
        assert_eq!(s(r"\\?\C:\a\..\b"), None);
        assert_eq!(s(r"\\?\C:\a\\b"), None, "empty component");
        assert_eq!(s(r"\\?\Volume{1234}\x"), None);
        assert_eq!(s(r"\\?\UNC\srv"), None);
        assert_eq!(s(r"\\?\GLOBALROOT\Device\x"), None);
        assert_eq!(s(r"\\?\C:dir"), None);
        assert_eq!(s(r"\\?\C:\a?b"), None);
        assert!(s(r"\\?\C:\console\conf").is_some());
        assert_eq!(s("\\\\?\\C:\\COM\u{b9}"), None, "superscript device name");
        assert_eq!(s(r"\\?\C:\dir\CONIN$"), None);
        assert_eq!(s(r"\\?\UNC\.\pipe\x"), None, "would become a device path");
        assert_eq!(s(r"\\?\UNC\?\x\y"), None);
        assert_eq!(s(r"\\?\UNC\srv\share.\y"), None);
    }

    #[test]
    fn folding_follows_the_flag() {
        assert_eq!(fold_name(OsStr::new("ReadMe.TXT"), true), "readme.txt");
        assert_eq!(fold_name(OsStr::new("ReadMe.TXT"), false), "ReadMe.TXT");
        assert_eq!(
            name_key(OsStr::new("A")) == name_key(OsStr::new("a")),
            NAMES_FOLD_CASE
        );
    }

    #[test]
    fn canonicalize_matches_std_off_windows() {
        let dir = tempfile::tempdir().unwrap();
        let got = canonicalize(dir.path()).unwrap();
        if !cfg!(windows) {
            assert_eq!(got, std::fs::canonicalize(dir.path()).unwrap());
        }
        assert!(got.is_dir());
    }
}
