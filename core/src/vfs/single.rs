//! A single compressed file that is not a tar (`notes.txt.gz`), shown as
//! a folder holding the decompressed file.

use super::format::{Compression, decoder, inner_name};
use super::index::{DataRef, Index, IndexBuilder, RawEntry};
use super::limits::{CancelRead, Counting, Exact, Guard, Limits};
use super::{Backend, VPath, VfsEntry, VfsKind};
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// An open single compressed file.
pub(crate) struct SingleBackend {
    path: PathBuf,
    compression: Compression,
    index: Index,
    limits: Limits,
}

fn stream(path: &Path, c: Compression, limits: Limits) -> io::Result<Box<dyn Read + Send>> {
    let (counted, input) = Counting::new(BufReader::new(File::open(path)?));
    Ok(Box::new(Guard::new(
        decoder(c, Box::new(counted))?,
        Some(input),
        limits,
    )))
}

impl SingleBackend {
    /// Opens `path`, decompressing it once to learn the size.
    pub fn open(
        path: &Path,
        compression: Compression,
        archive_name: &str,
        limits: Limits,
        cancel: &AtomicBool,
    ) -> io::Result<SingleBackend> {
        let mut data = CancelRead {
            inner: stream(path, compression, limits)?,
            cancel,
        };
        let size = io::copy(&mut data, &mut io::sink())?;
        let mut raw = RawEntry::new(
            inner_name(archive_name, compression),
            VfsKind::File,
            size,
            DataRef::Whole,
        );
        raw.modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let mut builder = IndexBuilder::new(limits.max_entries.max(2));
        builder.add(raw)?;
        Ok(SingleBackend {
            path: path.to_path_buf(),
            compression,
            index: builder.finish(),
            limits,
        })
    }
}

impl Backend for SingleBackend {
    fn format_name(&self) -> String {
        self.compression.suffix().trim_start_matches('.').to_owned()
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
        if node.data != DataRef::Whole {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{path} is not a file"),
            ));
        }
        let size = node.entry.size;
        Ok(Box::new(Exact::new(
            stream(&self.path, self.compression, self.limits)?,
            size,
            None,
        )))
    }
}
