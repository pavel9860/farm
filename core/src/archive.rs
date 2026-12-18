//! Browse ZIP archives as a virtual folder hierarchy -- ARC-001 (P0),
//! scoped down this slice to ZIP only. The spec's "zip, 7z, tar, tar.gz
//! at minimum" bar is not fully met yet -- 7z/tar/tar.gz are separate,
//! not-yet-started work.

use std::fs::File;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Lists only the immediate children of `internal_dir` within the
/// archive (empty string = root) -- matches "using the same navigation
/// ... commands as a real path" (one level at a time), not a flat dump
/// of every entry in the archive.
///
/// A malformed archive returns `Err`, never a partial or empty listing
/// dressed up as success -- ARC-001's explicit acceptance criterion.
///
/// Entry names are untrusted and normalized before listing: both `/` and
/// `\` separate components, empty and `.` components are dropped (so
/// absolute names list under the root), `..` is resolved lexically, and an
/// entry whose name climbs above the archive root (zip-slip, e.g.
/// `../../etc/passwd`) is left out. `internal_dir` is normalized the same
/// way; one that climbs above the root is an `InvalidInput` error. Each
/// name is listed once: a directory wins over a file of the same name, and
/// of two files the later entry wins. Only the central directory is read,
/// so encrypted entries are listed too.
pub fn list_zip_dir(path: &Path, internal_dir: &str) -> io::Result<Vec<ArchiveEntry>> {
    let file = File::open(path)?;
    let archive =
        zip::ZipArchive::new(file).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let prefix = normalize(internal_dir).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the directory lies outside the archive",
        )
    })?;

    // Name -> index in `results`.
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut results: Vec<ArchiveEntry> = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index_data(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let raw_name = entry
            .name()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let Some(parts) = normalize(&raw_name) else {
            continue; // escapes the archive root
        };
        if parts.len() <= prefix.len() || parts[..prefix.len()] != prefix[..] {
            continue; // not under this directory (or the directory itself)
        }
        let name = parts[prefix.len()];
        let is_dir =
            parts.len() > prefix.len() + 1 || entry.is_dir() || raw_name.ends_with(['/', '\\']);
        let size = if is_dir { 0 } else { entry.size() };
        match index.get(name) {
            None => {
                index.insert(name.to_string(), results.len());
                results.push(ArchiveEntry {
                    name: name.to_string(),
                    is_dir,
                    size,
                });
            }
            Some(&at) => {
                let existing = &mut results[at];
                if is_dir {
                    existing.is_dir = true;
                    existing.size = 0;
                } else if !existing.is_dir {
                    existing.size = size;
                }
            }
        }
    }

    Ok(results)
}

/// Splits an archive path into components (see [`list_zip_dir`]); `None`
/// if it climbs above the root.
fn normalize(name: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts)
}
