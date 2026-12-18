//! Tar archives, plain or compressed. The index is built by one pass over
//! the stream; plain tars are then read by seeking, compressed ones by
//! decompressing again up to the entry (or, for several entries, in one
//! pass in storage order).

use super::format::{Compression, decoder};
use super::index::{DataRef, Index, IndexBuilder, RawEntry, not_found};
use super::limits::{CancelRead, Counting, Exact, Guard, Limits};
use super::{Backend, VPath, VfsEntry, VfsKind, Visit, encrypted_error};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

/// An open tar archive.
pub(crate) struct TarBackend {
    path: PathBuf,
    compression: Compression,
    index: Index,
    limits: Limits,
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn raw_entry<R: Read>(entry: &tar::Entry<'_, R>) -> RawEntry {
    let header = entry.header();
    let t = header.entry_type();
    let name = lossy(&entry.path_bytes());
    let sparse = t.is_gnu_sparse();
    let kind = if t.is_dir() {
        VfsKind::Dir
    } else if t.is_symlink() {
        VfsKind::Symlink {
            target: entry
                .link_name_bytes()
                .map(|b| lossy(&b))
                .unwrap_or_default(),
        }
    } else if t.is_file() || t.is_contiguous() || sparse {
        VfsKind::File
    } else {
        VfsKind::Other
    };
    let data = if kind == VfsKind::File {
        DataRef::Offset {
            offset: entry.raw_file_position(),
            sparse,
        }
    } else {
        DataRef::None
    };
    let mut raw = RawEntry::new(name, kind, entry.size(), data);
    raw.modified = header
        .mtime()
        .ok()
        .map(|s| UNIX_EPOCH + Duration::from_secs(s));
    raw.mode = header.mode().ok().map(|m| m & 0o7777);
    raw
}

fn scan<R: Read>(
    entries: tar::Entries<'_, R>,
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> io::Result<()> {
    for entry in entries {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(super::cancelled_error());
        }
        let entry = entry?;
        builder.add(raw_entry(&entry))?;
    }
    Ok(())
}

impl TarBackend {
    pub fn open(
        path: &Path,
        compression: Compression,
        limits: Limits,
        cancel: &AtomicBool,
    ) -> io::Result<TarBackend> {
        let mut builder = IndexBuilder::new(limits.max_entries);
        if compression == Compression::None {
            let file = CancelRead {
                inner: BufReader::new(File::open(path)?),
                cancel,
            };
            let mut archive = tar::Archive::new(file);
            scan(archive.entries_with_seek()?, &mut builder, cancel)?;
        } else {
            let stream = CancelRead {
                inner: open_stream(path, compression, limits)?,
                cancel,
            };
            let mut archive = tar::Archive::new(stream);
            scan(archive.entries()?, &mut builder, cancel)?;
        }
        Ok(TarBackend {
            path: path.to_path_buf(),
            compression,
            index: builder.finish(),
            limits,
        })
    }

    fn file_node(&self, path: &VPath) -> io::Result<(u64, u64, bool)> {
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
        match node.data {
            DataRef::Offset { offset, sparse } => Ok((offset, node.entry.size, sparse)),
            _ => Err(not_found(path)),
        }
    }
}

/// The decompressed stream of the archive, guarded against bombs.
fn open_stream(
    path: &Path,
    compression: Compression,
    limits: Limits,
) -> io::Result<Box<dyn Read + Send>> {
    let (counted, input) = Counting::new(BufReader::new(File::open(path)?));
    let stream = decoder(compression, Box::new(counted))?;
    Ok(Box::new(Guard::new(stream, Some(input), limits)))
}

impl Backend for TarBackend {
    fn format_name(&self) -> String {
        format!("tar{}", self.compression.suffix())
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
        let (offset, size, sparse) = self.file_node(path)?;
        if sparse {
            return Ok(Box::new(Exact::new(self.open_by_pass(offset)?, size, None)));
        }
        if self.compression == Compression::None {
            let mut file = File::open(&self.path)?;
            file.seek(SeekFrom::Start(offset))?;
            return Ok(Box::new(Exact::new(
                BufReader::new(file).take(size),
                size,
                None,
            )));
        }
        let mut stream = open_stream(&self.path, self.compression, self.limits)?;
        let skipped = io::copy(&mut (&mut stream).take(offset), &mut io::sink())?;
        if skipped < offset {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the archive ends early (truncated)",
            ));
        }
        Ok(Box::new(Exact::new(stream.take(size), size, None)))
    }

    fn read_many(&self, paths: &[VPath], visit: &mut Visit<'_>) -> io::Result<()> {
        if self.compression == Compression::None {
            for path in paths {
                let keep_going = match self.open(path) {
                    Ok(mut r) => visit(path, Ok(&mut *r)),
                    Err(e) => visit(path, Err(e)),
                };
                if !keep_going {
                    return Ok(());
                }
            }
            return Ok(());
        }
        let mut wanted: HashMap<u64, VPath> = HashMap::new();
        for path in paths {
            match self.file_node(path) {
                Ok((offset, _, _)) => {
                    wanted.insert(offset, path.clone());
                }
                Err(e) => {
                    if !visit(path, Err(e)) {
                        return Ok(());
                    }
                }
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let stream = open_stream(&self.path, self.compression, self.limits)?;
        let mut archive = tar::Archive::new(stream);
        for entry in archive.entries()? {
            let mut entry = entry?;
            if let Some(path) = wanted.remove(&entry.raw_file_position()) {
                if !visit(&path, Ok(&mut entry)) {
                    return Ok(());
                }
                if wanted.is_empty() {
                    return Ok(());
                }
            }
        }
        for (_, path) in wanted {
            if !visit(&path, Err(not_found(&path))) {
                break;
            }
        }
        Ok(())
    }

    fn hidden(&self) -> Vec<(String, String)> {
        self.index.hidden().to_vec()
    }
}

impl TarBackend {
    /// Streams the entry whose data starts at `offset` from a thread
    /// that walks the archive (sparse entries are not contiguous).
    fn open_by_pass(&self, offset: u64) -> io::Result<Box<dyn Read + Send>> {
        let (reader, mut writer) = io::pipe()?;
        let path = self.path.clone();
        let (compression, limits) = (self.compression, self.limits);
        std::thread::Builder::new()
            .name("farm-tar-entry".into())
            .spawn(move || -> io::Result<()> {
                let stream = open_stream(&path, compression, limits)?;
                let mut archive = tar::Archive::new(stream);
                for entry in archive.entries()? {
                    let mut entry = entry?;
                    if entry.raw_file_position() == offset {
                        io::copy(&mut entry, &mut writer)?;
                        return Ok(());
                    }
                }
                Ok(())
            })?;
        Ok(Box::new(reader))
    }
}
