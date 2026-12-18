//! Bounded, block-cached random access to the viewed file.

use std::collections::VecDeque;
use std::fs::File;
use std::io;

/// Size of one cached block. Even, so UTF-16 code units never straddle two blocks.
pub(super) const BLOCK: u64 = 64 * 1024;
/// Blocks kept in the LRU cache (2 MiB total).
const MAX_BLOCKS: usize = 32;

/// The open file plus a small LRU block cache. The length is a snapshot taken
/// at open/reload time; reads never go past it. Reads are positional, so a
/// copy of the handle can be read on another thread at the same time.
pub(super) struct Source {
    file: File,
    len: u64,
    blocks: VecDeque<(u64, Vec<u8>)>,
}

impl Source {
    pub(super) fn new(file: File, len: u64) -> Self {
        Self {
            file,
            len,
            blocks: VecDeque::new(),
        }
    }

    pub(super) fn len(&self) -> u64 {
        self.len
    }

    /// A source over a new handle to the same open file, with the same
    /// length snapshot and an empty cache.
    pub(super) fn try_clone(&self) -> io::Result<Source> {
        Ok(Source::new(self.file.try_clone()?, self.len))
    }

    /// Current on-disk length of the open handle.
    pub(super) fn stat_len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    /// Replaces the length snapshot and drops every cached block.
    pub(super) fn set_len(&mut self, len: u64) {
        self.len = len;
        self.blocks.clear();
    }

    /// Returns block `idx` (bytes `[idx * BLOCK, ..)`), shorter than `BLOCK`
    /// at EOF and empty past it.
    pub(super) fn block(&mut self, idx: u64) -> io::Result<&[u8]> {
        if let Some(i) = self.blocks.iter().position(|(k, _)| *k == idx) {
            if i + 1 != self.blocks.len()
                && let Some(entry) = self.blocks.remove(i)
            {
                self.blocks.push_back(entry);
            }
        } else {
            let data = self.read_block(idx)?;
            if self.blocks.len() >= MAX_BLOCKS {
                self.blocks.pop_front();
            }
            self.blocks.push_back((idx, data));
        }
        Ok(self.blocks.back().map_or(&[][..], |(_, d)| d.as_slice()))
    }

    fn read_block(&mut self, idx: u64) -> io::Result<Vec<u8>> {
        let start = idx.saturating_mul(BLOCK);
        if start >= self.len {
            return Ok(Vec::new());
        }
        let mut data = vec![0; BLOCK.min(self.len - start) as usize];
        let n = self.read_uncached(start, &mut data)?;
        data.truncate(n);
        Ok(data)
    }

    /// Byte at `off`, or `None` past EOF.
    pub(super) fn byte(&mut self, off: u64) -> io::Result<Option<u8>> {
        let block = self.block(off / BLOCK)?;
        Ok(block.get((off % BLOCK) as usize).copied())
    }

    /// Copies bytes `[start, end)` (clipped to EOF). Callers keep the range bounded.
    pub(super) fn read(&mut self, start: u64, end: u64) -> io::Result<Vec<u8>> {
        let end = end.min(self.len);
        let mut out = Vec::with_capacity(end.saturating_sub(start) as usize);
        let mut pos = start;
        while pos < end {
            let bstart = pos - pos % BLOCK;
            let block = self.block(pos / BLOCK)?;
            let lo = (pos - bstart) as usize;
            let hi = (block.len() as u64).min(end - bstart) as usize;
            if hi <= lo {
                break;
            }
            out.extend_from_slice(&block[lo..hi]);
            pos = bstart + hi as u64;
        }
        Ok(out)
    }

    /// Reads up to `buf.len()` bytes at `off` without touching the cache
    /// (used by search, which streams far more than the cache holds).
    /// Returns how many bytes were read; fewer only at EOF.
    pub(super) fn read_uncached(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        let avail = self.len.saturating_sub(off).min(buf.len() as u64) as usize;
        let mut filled = 0;
        while filled < avail {
            match read_at(&self.file, &mut buf[filled..avail], off + filled as u64) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(filled)
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, off)
}

/// `seek_read` moves the handle's position, but every read here names its
/// own offset, so that does not matter.
#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, off)
}

#[cfg(not(any(unix, windows)))]
fn read_at(mut file: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(off))?;
    file.read(buf)
}
