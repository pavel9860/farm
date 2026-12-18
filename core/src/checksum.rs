//! File checksums (SHA-256, SHA-1, MD5, BLAKE3): computing them streamed
//! with progress and cancellation, and writing and verifying checksum
//! files in the `sha256sum` format (`<hex>  <name>` per line).
//!
//! Hashing reads whole files, so callers run it on a worker thread.

use crate::os_bytes;
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 1 << 20;

/// A checksum algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Algorithm {
    /// SHA-256 (the default).
    #[default]
    Sha256,
    /// SHA-1.
    Sha1,
    /// MD5.
    Md5,
    /// BLAKE3 (256-bit output).
    Blake3,
}

impl Algorithm {
    /// Every algorithm, default first.
    pub const ALL: [Algorithm; 4] = [
        Algorithm::Sha256,
        Algorithm::Sha1,
        Algorithm::Md5,
        Algorithm::Blake3,
    ];

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Algorithm::Sha256 => "SHA-256",
            Algorithm::Sha1 => "SHA-1",
            Algorithm::Md5 => "MD5",
            Algorithm::Blake3 => "BLAKE3",
        }
    }

    /// Conventional extension of a checksum file (`sha256`, `sha1`, `md5`,
    /// `b3`).
    pub fn extension(self) -> &'static str {
        match self {
            Algorithm::Sha256 => "sha256",
            Algorithm::Sha1 => "sha1",
            Algorithm::Md5 => "md5",
            Algorithm::Blake3 => "b3",
        }
    }

    /// The algorithm of a checksum file named `name`, by its extension
    /// (case-insensitive).
    pub fn of_checksum_file(name: &OsStr) -> Option<Algorithm> {
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        Algorithm::ALL.into_iter().find(|a| a.extension() == ext)
    }

    /// Length of the hex digest.
    pub fn hex_len(self) -> usize {
        match self {
            Algorithm::Sha256 | Algorithm::Blake3 => 64,
            Algorithm::Sha1 => 40,
            Algorithm::Md5 => 32,
        }
    }
}

enum Hasher {
    Sha256(Sha256),
    Sha1(Sha1),
    Md5(Md5),
    Blake3(Box<blake3::Hasher>),
}

impl Hasher {
    fn new(algorithm: Algorithm) -> Hasher {
        match algorithm {
            Algorithm::Sha256 => Hasher::Sha256(Sha256::new()),
            Algorithm::Sha1 => Hasher::Sha1(Sha1::new()),
            Algorithm::Md5 => Hasher::Md5(Md5::new()),
            Algorithm::Blake3 => Hasher::Blake3(Box::new(blake3::Hasher::new())),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha1(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
            Hasher::Blake3(h) => {
                h.update(data);
            }
        }
    }

    fn finish_hex(self) -> String {
        match self {
            Hasher::Sha256(h) => hex(&h.finalize()),
            Hasher::Sha1(h) => hex(&h.finalize()),
            Hasher::Md5(h) => hex(&h.finalize()),
            Hasher::Blake3(h) => hex(h.finalize().as_bytes()),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    s
}

/// Hashes everything `reader` yields, in 1 MiB chunks, calling `progress`
/// with the byte count of each chunk. Returns the lower-case hex digest.
/// Fails with [`io::ErrorKind::Interrupted`] once `cancel` is set.
pub fn hash_reader(
    mut reader: impl Read,
    algorithm: Algorithm,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<String> {
    let mut hasher = Hasher::new(algorithm);
    let mut buf = vec![0u8; CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        progress(n as u64);
    }
    Ok(hasher.finish_hex())
}

/// [`hash_reader`] over the regular file at `path` (following symbolic
/// links). Anything else, such as a FIFO or a device, is refused without
/// waiting for it.
pub fn hash_file(
    path: &Path,
    algorithm: Algorithm,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<String> {
    hash_reader(open_regular(path)?, algorithm, cancel, progress)
}

/// Opens `path` for reading if it is a regular file. On unix the open does
/// not block on a FIFO (reads from a regular file ignore `O_NONBLOCK`).
fn open_regular(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Whether a listed name stays inside the checksum file's folder: a
/// relative path without `..` components.
fn stays_inside(name: &OsStr) -> bool {
    Path::new(name)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// One line of a checksum file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumLine {
    /// Lower-case hex digest.
    pub hex: String,
    /// File name or relative path, as written.
    pub name: OsString,
}

/// A `sha256sum`-format line for `name`: `<hex>  <name>\n`. Like GNU
/// coreutils, a name with a backslash or line break is escaped and the
/// line starts with a backslash.
pub fn format_line(hex: &str, name: &OsStr) -> Vec<u8> {
    let lossy;
    let bytes = match os_bytes::bytes(name) {
        Some(b) => b,
        None => {
            lossy = name.to_string_lossy();
            lossy.as_bytes()
        }
    };
    let escape = bytes.iter().any(|&b| matches!(b, b'\\' | b'\n' | b'\r'));
    let mut out = Vec::with_capacity(hex.len() + bytes.len() + 4);
    if escape {
        out.push(b'\\');
    }
    out.extend_from_slice(hex.as_bytes());
    out.extend_from_slice(b"  ");
    for &b in bytes {
        match b {
            b'\\' if escape => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b => out.push(b),
        }
    }
    out.push(b'\n');
    out
}

fn unescape(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut it = bytes.iter();
    while let Some(&b) = it.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match it.next()? {
            b'\\' => out.push(b'\\'),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            _ => return None,
        }
    }
    Some(out)
}

fn parse_line(line: &[u8]) -> Option<ChecksumLine> {
    let (escaped, line) = match line.strip_prefix(b"\\") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let space = line.iter().position(|&b| b == b' ')?;
    let (hex, rest) = line.split_at(space);
    if hex.is_empty() || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    // "<hex>  name" (text mode) or "<hex> *name" (binary mode).
    let name = rest
        .strip_prefix(b"  ")
        .or_else(|| rest.strip_prefix(b" *"))?;
    if name.is_empty() {
        return None;
    }
    let name = if escaped {
        unescape(name)?
    } else {
        name.to_vec()
    };
    Some(ChecksumLine {
        hex: String::from_utf8(hex.to_ascii_lowercase()).ok()?,
        name: os_bytes::name(&name)?,
    })
}

/// Parses a checksum file. Returns its lines and the number of lines that
/// are neither entries, blank, nor `#` comments.
pub fn parse_checksum_file(text: &[u8]) -> (Vec<ChecksumLine>, usize) {
    let mut lines = Vec::new();
    let mut malformed = 0;
    for line in text.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) || line.starts_with(b"#") {
            continue;
        }
        match parse_line(line) {
            Some(entry) => lines.push(entry),
            None => malformed += 1,
        }
    }
    (lines, malformed)
}

/// The outcome of verifying one listed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyStatus {
    /// The digest matches.
    Ok,
    /// The digest differs.
    Failed,
    /// The file does not exist.
    Missing,
    /// The file could not be read; the error message.
    Error(String),
}

/// Verifies `lines` against the files they name, relative to `dir`. A
/// name that is absolute or climbs out with `..` is not read and gets an
/// [`VerifyStatus::Error`], as does anything that is not a regular file.
/// `progress` receives the byte count of each chunk read. Fails with
/// [`io::ErrorKind::Interrupted`] once `cancel` is set.
pub fn verify(
    dir: &Path,
    lines: &[ChecksumLine],
    algorithm: Algorithm,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<Vec<VerifyStatus>> {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if !stays_inside(&line.name) {
            out.push(VerifyStatus::Error(
                "refused: the path leads outside the checksum file's folder".into(),
            ));
            continue;
        }
        let path = dir.join(&line.name);
        let status = match hash_file(&path, algorithm, cancel, progress) {
            Ok(hex) if hex == line.hex => VerifyStatus::Ok,
            Ok(_) => VerifyStatus::Failed,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Err(e) if e.kind() == io::ErrorKind::NotFound => VerifyStatus::Missing,
            Err(e) => VerifyStatus::Error(e.to_string()),
        };
        out.push(status);
    }
    Ok(out)
}
