//! Recognizing archive formats by content and name, and the streaming
//! decompressors for compressed tars and single compressed files.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

/// A compression layer around a tar or a single file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Compression {
    /// Not compressed.
    None,
    /// gzip (`.gz`).
    Gzip,
    /// bzip2 (`.bz2`).
    Bzip2,
    /// xz (`.xz`).
    Xz,
    /// Zstandard (`.zst`).
    Zstd,
}

impl Compression {
    /// The usual file-name suffix, with its dot (`.gz`); empty for none.
    pub fn suffix(self) -> &'static str {
        match self {
            Compression::None => "",
            Compression::Gzip => ".gz",
            Compression::Bzip2 => ".bz2",
            Compression::Xz => ".xz",
            Compression::Zstd => ".zst",
        }
    }
}

/// What kind of archive a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchiveFormat {
    /// ZIP (also jar and friends).
    Zip,
    /// A tar, possibly compressed.
    Tar(Compression),
    /// One compressed file that is not a tar; shown as a folder holding
    /// the decompressed file.
    Compressed(Compression),
    /// 7-Zip, read through an external tool.
    SevenZip,
    /// RAR, read through an external tool.
    Rar,
}

impl ArchiveFormat {
    /// Whether the format needs an external program.
    pub fn is_external(self) -> bool {
        matches!(self, ArchiveFormat::SevenZip | ArchiveFormat::Rar)
    }
}

/// Name suffixes treated as archives, longest first.
const SUFFIXES: &[&str] = &[
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst", ".tar",
    ".zip", ".jar", ".7z", ".rar", ".gz", ".bz2", ".xz", ".zst",
];

/// Whether a file name looks like an archive farm can open, by its
/// suffix (case-insensitive).
pub fn has_archive_suffix(name: &OsStr) -> bool {
    let lower = name.to_string_lossy().to_lowercase();
    SUFFIXES
        .iter()
        .any(|s| lower.len() > s.len() && lower.ends_with(s))
}

fn compression_of(head: &[u8]) -> Option<Compression> {
    if head.starts_with(&[0x1f, 0x8b]) {
        Some(Compression::Gzip)
    } else if head.starts_with(b"BZh") {
        Some(Compression::Bzip2)
    } else if head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        Some(Compression::Xz)
    } else if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Some(Compression::Zstd)
    } else {
        None
    }
}

/// Whether a 512-byte block is a tar header: the `ustar` magic, or an old
/// header whose checksum is right.
pub(crate) fn is_tar_header(block: &[u8]) -> bool {
    if block.len() < 512 {
        return false;
    }
    if &block[257..262] == b"ustar" {
        return true;
    }
    let field = &block[148..156];
    let text: String = field
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as char)
        .collect();
    let Ok(stored) = u32::from_str_radix(text.trim(), 8) else {
        return false;
    };
    let sum: u32 = block
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u32::from(b)
            }
        })
        .sum();
    block[0] != 0 && sum == stored
}

/// Reads up to `buf.len()` bytes, fewer only at end of input.
fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Recognizes the archive format of the file at `path` by its content.
/// `None` means it is not an archive farm can read.
pub fn detect(path: &Path) -> io::Result<Option<ArchiveFormat>> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 512];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Some(ArchiveFormat::Zip));
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Ok(Some(ArchiveFormat::SevenZip));
    }
    if head.starts_with(b"Rar!\x1a\x07") {
        return Ok(Some(ArchiveFormat::Rar));
    }
    if is_tar_header(head) {
        return Ok(Some(ArchiveFormat::Tar(Compression::None)));
    }
    let Some(c) = compression_of(head) else {
        return Ok(None);
    };
    let mut inner = decoder(c, Box::new(File::open(path)?))?;
    let mut block = [0u8; 512];
    let tar = match read_up_to(&mut inner, &mut block) {
        Ok(n) => n == 512 && is_tar_header(&block),
        Err(_) => false,
    };
    Ok(Some(if tar {
        ArchiveFormat::Tar(c)
    } else {
        ArchiveFormat::Compressed(c)
    }))
}

/// Most memory the xz decoder may use, in KiB.
const XZ_MEM_LIMIT_KB: u32 = 512 * 1024;

/// A streaming decompressor over `input`.
pub(crate) fn decoder(
    c: Compression,
    input: Box<dyn Read + Send>,
) -> io::Result<Box<dyn Read + Send>> {
    Ok(match c {
        Compression::None => input,
        Compression::Gzip => Box::new(flate2::read::MultiGzDecoder::new(BufReader::new(input))),
        Compression::Bzip2 => Box::new(bzip2::read::MultiBzDecoder::new(input)),
        Compression::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(
            BufReader::new(input),
            true,
            XZ_MEM_LIMIT_KB,
        )),
        Compression::Zstd => Box::new(ZstdReader::new(BufReader::new(input))?),
    })
}

/// A Zstandard decoder that reads every frame of a multi-frame stream.
struct ZstdReader<R: BufRead> {
    dec: Option<ruzstd::decoding::StreamingDecoder<R, ruzstd::decoding::FrameDecoder>>,
}

fn zstd_error(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

impl<R: BufRead> ZstdReader<R> {
    fn new(source: R) -> io::Result<Self> {
        let dec = ruzstd::decoding::StreamingDecoder::new(source).map_err(zstd_error)?;
        Ok(ZstdReader { dec: Some(dec) })
    }
}

impl<R: BufRead> Read for ZstdReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let Some(dec) = self.dec.as_mut() else {
                return Ok(0);
            };
            let n = dec.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            let Some(dec) = self.dec.take() else {
                return Ok(0);
            };
            let mut source = dec.into_inner();
            if source.fill_buf()?.is_empty() {
                return Ok(0);
            }
            self.dec = Some(ruzstd::decoding::StreamingDecoder::new(source).map_err(zstd_error)?);
        }
    }
}

/// The name of the file inside a single compressed file `archive_name`:
/// the name without its compression suffix.
pub(crate) fn inner_name(archive_name: &str, c: Compression) -> String {
    let lower = archive_name.to_lowercase();
    let suffix = c.suffix();
    if !suffix.is_empty() && lower.ends_with(suffix) && archive_name.len() > suffix.len() {
        archive_name[..archive_name.len() - suffix.len()].to_owned()
    } else {
        format!("{archive_name}.out")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        for name in ["a.zip", "B.TAR.GZ", "c.tgz", "d.7z", "e.rar", "f.txt.zst"] {
            assert!(has_archive_suffix(OsStr::new(name)), "{name}");
        }
        for name in ["a.txt", ".zip", "zip"] {
            assert!(!has_archive_suffix(OsStr::new(name)), "{name}");
        }
    }

    #[test]
    fn inner_names() {
        assert_eq!(inner_name("notes.txt.gz", Compression::Gzip), "notes.txt");
        assert_eq!(inner_name("X.ZST", Compression::Zstd), "X");
        assert_eq!(inner_name("weird", Compression::Xz), "weird.out");
    }
}
