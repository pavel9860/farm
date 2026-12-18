//! ZIP archives: the central directory is the index; entries are
//! streamed straight from the file, decompressed here so that every
//! reader owns its file handle and checks size and checksum.

use super::format::{Compression, decoder};
use super::index::{DataRef, Index, IndexBuilder, RawEntry};
use super::limits::{Counting, Exact, Guard, Limits};
use super::{Backend, VPath, VfsEntry, VfsKind, encrypted_error};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// An open ZIP archive.
pub(crate) struct ZipBackend {
    path: PathBuf,
    index: Index,
    archive: Mutex<zip::ZipArchive<File>>,
    limits: Limits,
}

fn invalid(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day number from [`days_from_civil`].
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A ZIP timestamp as a time, taking it as UTC.
fn zip_time(t: zip::DateTime) -> Option<SystemTime> {
    if !t.is_valid() {
        return None;
    }
    let days = days_from_civil(
        i64::from(t.year()),
        u32::from(t.month()),
        u32::from(t.day()),
    );
    let secs = days * 86_400
        + i64::from(t.hour()) * 3600
        + i64::from(t.minute()) * 60
        + i64::from(t.second());
    u64::try_from(secs)
        .ok()
        .map(|s| UNIX_EPOCH + Duration::from_secs(s))
}

/// Longest symbolic-link target read from an entry.
const MAX_LINK: u64 = 4096;

impl ZipBackend {
    pub fn open(path: &Path, limits: Limits) -> io::Result<ZipBackend> {
        let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(invalid)?;
        if archive.len() > limits.max_entries {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the archive has more than {} entries", limits.max_entries),
            ));
        }
        let mut builder = IndexBuilder::new(limits.max_entries);
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        let mut links: Vec<usize> = Vec::new();
        let mut raws: Vec<RawEntry> = Vec::with_capacity(archive.len());
        for i in 0..archive.len() {
            let e = archive.by_index_data(i).map_err(invalid)?;
            let name = match e.name() {
                Ok(n) => n.into_owned(),
                Err(_) => String::from_utf8_lossy(e.name_raw()).into_owned(),
            };
            let kind = if e.is_dir() {
                VfsKind::Dir
            } else if e.is_symlink() {
                links.push(i);
                VfsKind::Symlink {
                    target: String::new(),
                }
            } else {
                VfsKind::File
            };
            if kind == VfsKind::File {
                ranges.push((e.header_start(), e.compressed_size()));
            }
            let mut raw = RawEntry::new(name, kind, e.size(), DataRef::Index(i));
            raw.modified = e.last_modified().and_then(zip_time);
            raw.mode = e.unix_mode().map(|m| m & 0o7777);
            raw.encrypted = e.encrypted();
            raws.push(raw);
        }
        check_overlaps(&mut ranges)?;
        for i in links {
            let target = read_link_target(&mut archive, i).unwrap_or_default();
            raws[i].kind = VfsKind::Symlink { target };
        }
        for raw in raws {
            builder.add(raw)?;
        }
        Ok(ZipBackend {
            path: path.to_path_buf(),
            index: builder.finish(),
            archive: Mutex::new(archive),
            limits,
        })
    }
}

/// Refuses archives whose entries share data: the trick behind
/// non-recursive zip bombs.
fn check_overlaps(ranges: &mut [(u64, u64)]) -> io::Result<()> {
    ranges.sort_unstable();
    for pair in ranges.windows(2) {
        let (start, len) = pair[0];
        if start.saturating_add(len) > pair[1].0 || start == pair[1].0 {
            return Err(super::limit_error(
                "entries of this archive overlap (possible zip bomb)",
            ));
        }
    }
    Ok(())
}

fn read_link_target(archive: &mut zip::ZipArchive<File>, i: usize) -> io::Result<String> {
    let entry = archive.by_index(i).map_err(invalid)?;
    let mut buf = Vec::new();
    entry.take(MAX_LINK).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

impl Backend for ZipBackend {
    fn format_name(&self) -> String {
        "zip".into()
    }

    fn read_dir(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        self.index.read_dir(path)
    }

    fn stat(&self, path: &VPath) -> io::Result<VfsEntry> {
        self.index.stat(path)
    }

    fn walk(&self, path: &VPath) -> io::Result<Vec<(VPath, VfsEntry)>> {
        self.index.walk(path)
    }

    fn open(&self, path: &VPath) -> io::Result<Box<dyn Read + Send>> {
        let node = self.index.node(path)?;
        if node.entry.kind != VfsKind::File {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{path} is not a file"),
            ));
        }
        if node.entry.encrypted {
            return Err(encrypted_error(path));
        }
        let DataRef::Index(i) = node.data else {
            return Err(super::index::not_found(path));
        };
        let (start, csize, size, method, crc) = {
            let mut archive = self.archive.lock().unwrap_or_else(|e| e.into_inner());
            let f = archive.by_index_raw(i).map_err(invalid)?;
            let start = f.data_start().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "cannot locate the entry's data")
            })?;
            (
                start,
                f.compressed_size(),
                f.size(),
                f.compression(),
                f.crc32(),
            )
        };
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(start))?;
        let (counted, input) = Counting::new(BufReader::new(file).take(csize));
        let raw: Box<dyn Read + Send> = Box::new(counted);
        use zip::CompressionMethod as M;
        let data: Box<dyn Read + Send> = if method == M::STORE {
            raw
        } else if method == M::DEFLATE {
            Box::new(flate2::read::DeflateDecoder::new(raw))
        } else if method == M::BZIP2 {
            decoder(Compression::Bzip2, raw)?
        } else if method == M::ZSTD {
            decoder(Compression::Zstd, raw)?
        } else if method == M::XZ {
            decoder(Compression::Xz, raw)?
        } else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{path} uses compression method {method:?}, which farm cannot read"),
            ));
        };
        let exact = Exact::new(data, size, Some(crc));
        Ok(Box::new(Guard::new(exact, Some(input), self.limits)))
    }

    fn hidden(&self) -> Vec<(String, String)> {
        self.index.hidden().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 12, 18), (1980, 1, 1)] {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d));
        }
        assert_eq!(days_from_civil(1970, 1, 2), 1);
    }

    #[test]
    fn overlapping_ranges_are_refused() {
        assert!(check_overlaps(&mut [(0, 10), (10, 5)]).is_ok());
        assert!(check_overlaps(&mut [(0, 10), (5, 5)]).is_err());
        assert!(check_overlaps(&mut [(0, 0), (0, 5)]).is_err());
    }
}
