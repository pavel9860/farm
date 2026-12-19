//! Builders for test archives in every supported format, including
//! hostile ones (raw names the safe writers refuse).
#![allow(dead_code)]

use farm_core::vfs::Compression;
use std::io::Write;
use std::path::{Path, PathBuf};

/// One archive member.
#[derive(Clone, Debug)]
pub enum Member {
    Dir(&'static str),
    File(&'static str, Vec<u8>),
    Link(&'static str, &'static str),
}

pub use Member::{Dir, File, Link};

pub fn file(name: &'static str, data: &str) -> Member {
    File(name, data.as_bytes().to_vec())
}

/// The standard tree: two folders, files, a nested file and a link.
pub fn sample() -> Vec<Member> {
    vec![
        Dir("docs"),
        file("docs/readme.txt", "hello archive"),
        file("docs/deep/inner.txt", "deep data"),
        file("top.txt", "top level"),
        Link("docs/link", "readme.txt"),
    ]
}

/// Fixed modification time of every member: 2021-03-04 05:06:08 UTC.
pub const MTIME: u64 = 1_614_834_368;

/// A tar with raw (unchecked) member names.
pub fn tar(members: &[Member]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for m in members {
        let mut h = tar::Header::new_gnu();
        let (name, data, kind): (&str, &[u8], tar::EntryType) = match m {
            Dir(n) => (n, b"", tar::EntryType::Directory),
            File(n, d) => (n, d.as_slice(), tar::EntryType::Regular),
            Link(n, _) => (n, b"", tar::EntryType::Symlink),
        };
        {
            let gnu = h.as_gnu_mut().unwrap();
            let bytes = name.as_bytes();
            gnu.name[..bytes.len()].copy_from_slice(bytes);
        }
        h.set_entry_type(kind);
        h.set_size(data.len() as u64);
        h.set_mode(if kind == tar::EntryType::Directory {
            0o755
        } else {
            0o640
        });
        h.set_mtime(MTIME);
        if let Link(_, target) = m {
            let gnu = h.as_gnu_mut().unwrap();
            gnu.linkname[..target.len()].copy_from_slice(target.as_bytes());
        }
        h.set_cksum();
        b.append(&h, data).unwrap();
    }
    b.into_inner().unwrap()
}

pub fn compress(data: &[u8], c: Compression) -> Vec<u8> {
    match c {
        Compression::None => data.to_vec(),
        Compression::Gzip => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        }
        Compression::Bzip2 => {
            let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        }
        Compression::Xz => {
            let mut e =
                lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1))
                    .unwrap();
            e.write_all(data).unwrap();
            e.finish().unwrap()
        }
        Compression::Zstd => {
            ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
        }
    }
}

/// A zip built with the zip crate (safe names only).
pub fn zip(members: &[Member]) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let t = zip::DateTime::from_date_and_time(2021, 3, 4, 5, 6, 8).unwrap();
    let opts = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::DEFLATE)
        .last_modified_time(t)
        .unix_permissions(0o640);
    for m in members {
        match m {
            Dir(n) => z.add_directory(format!("{n}/"), opts).unwrap(),
            File(n, d) => {
                z.start_file(*n, opts).unwrap();
                z.write_all(d).unwrap();
            }
            Link(n, t) => z.add_symlink(*n, *t, opts).unwrap(),
        }
    }
    z.finish().unwrap().into_inner()
}

/// A stored zip with raw names and general-purpose `flags` per entry.
pub fn raw_zip(entries: &[(&[u8], &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let le16 = |v: u16| v.to_le_bytes();
    let le32 = |v: u32| v.to_le_bytes();
    for (name, data, flags) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        out.extend_from_slice(&le32(0x0403_4b50));
        out.extend_from_slice(&le16(20));
        out.extend_from_slice(&le16(*flags));
        out.extend_from_slice(&le16(0));
        out.extend_from_slice(&le16(0));
        out.extend_from_slice(&le16(0x21));
        out.extend_from_slice(&le32(crc));
        out.extend_from_slice(&le32(data.len() as u32));
        out.extend_from_slice(&le32(data.len() as u32));
        out.extend_from_slice(&le16(name.len() as u16));
        out.extend_from_slice(&le16(0));
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(&le32(0x0201_4b50));
        central.extend_from_slice(&le16(20));
        central.extend_from_slice(&le16(20));
        central.extend_from_slice(&le16(*flags));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0x21));
        central.extend_from_slice(&le32(crc));
        central.extend_from_slice(&le32(data.len() as u32));
        central.extend_from_slice(&le32(data.len() as u32));
        central.extend_from_slice(&le16(name.len() as u16));
        central.extend_from_slice(&[0; 8]);
        central.extend_from_slice(&le32(0));
        central.extend_from_slice(&le32(offset));
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&le32(0x0605_4b50));
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&le16(entries.len() as u16));
    out.extend_from_slice(&le16(entries.len() as u16));
    out.extend_from_slice(&le32(central.len() as u32));
    out.extend_from_slice(&le32(cd_offset));
    out.extend_from_slice(&le16(0));
    out
}

/// Writes `bytes` to `dir/name` and returns the path.
pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Every built-in tar flavour with its file suffix.
pub const TARS: &[(Compression, &str)] = &[
    (Compression::None, "t.tar"),
    (Compression::Gzip, "t.tar.gz"),
    (Compression::Bzip2, "t.tar.bz2"),
    (Compression::Xz, "t.tar.xz"),
    (Compression::Zstd, "t.tar.zst"),
];
