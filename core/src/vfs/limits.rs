//! Limits that protect against archive bombs, and the readers that
//! enforce them while data is decompressed.

use std::fmt;
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Bounds on what reading an archive may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most entries an archive may have.
    pub max_entries: usize,
    /// Most bytes one extraction (or one temporary copy for viewing) may
    /// write.
    pub max_total: u64,
    /// Most decompressed bytes per compressed byte read, once more than
    /// [`ratio_grace`](Self::ratio_grace) bytes were produced.
    pub max_ratio: u64,
    /// Output below which the ratio is not checked.
    pub ratio_grace: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 1_000_000,
            max_total: 1 << 40,
            max_ratio: 1000,
            ratio_grace: 64 << 20,
        }
    }
}

/// The error payload of a limit violation; see [`is_limit_error`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitExceeded(pub String);

impl fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LimitExceeded {}

/// An I/O error carrying [`LimitExceeded`].
pub fn limit_error(message: impl Into<String>) -> io::Error {
    io::Error::other(LimitExceeded(message.into()))
}

/// Whether `err` reports a limit violation (a likely archive bomb).
pub fn is_limit_error(err: &io::Error) -> bool {
    err.get_ref().is_some_and(|e| e.is::<LimitExceeded>())
}

/// The error payload of a cancelled read; see [`is_cancelled`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// The error a cancelled read returns. Its kind is not `Interrupted`, so
/// copy loops that retry interrupted reads stop on it.
pub fn cancelled_error() -> io::Error {
    io::Error::other(Cancelled)
}

/// Whether `err` reports a cancellation.
pub fn is_cancelled(err: &io::Error) -> bool {
    err.get_ref().is_some_and(|e| e.is::<Cancelled>())
}

/// The error payload of a listing that a remote backend has not fetched
/// yet; see [`is_not_loaded`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotLoaded;

impl fmt::Display for NotLoaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the folder has not been read from the server yet")
    }
}

impl std::error::Error for NotLoaded {}

/// The error [`Backend::read_dir_cached`](super::Backend::read_dir_cached)
/// returns for a folder that must be fetched first.
pub fn not_loaded_error() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, NotLoaded)
}

/// Whether `err` reports a listing that must be fetched first.
pub fn is_not_loaded(err: &io::Error) -> bool {
    err.get_ref().is_some_and(|e| e.is::<NotLoaded>())
}

/// Counts the bytes read through it into a shared counter.
pub(crate) struct Counting<R> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R> Counting<R> {
    pub fn new(inner: R) -> (Counting<R>, Arc<AtomicU64>) {
        let count = Arc::new(AtomicU64::new(0));
        (
            Counting {
                inner,
                count: Arc::clone(&count),
            },
            count,
        )
    }
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Wraps decompressed data: fails once more than `max_total` bytes came
/// out, once the output exceeds `max_ratio` times the compressed input
/// (after the grace amount), and when the cancel flag is set.
pub(crate) struct Guard<R> {
    inner: R,
    produced: u64,
    input: Option<Arc<AtomicU64>>,
    limits: Limits,
    cancel: Option<Arc<AtomicBool>>,
}

impl<R> Guard<R> {
    pub fn new(inner: R, input: Option<Arc<AtomicU64>>, limits: Limits) -> Guard<R> {
        Guard {
            inner,
            produced: 0,
            input,
            limits,
            cancel: None,
        }
    }

    fn check(&self) -> io::Result<()> {
        if self.produced > self.limits.max_total {
            return Err(limit_error(format!(
                "the data is larger than the {} limit (possible archive bomb)",
                crate::view::format_size(self.limits.max_total)
            )));
        }
        if self.produced > self.limits.ratio_grace
            && let Some(input) = &self.input
        {
            let consumed = input.load(Ordering::Relaxed).max(1);
            if self.produced / consumed > self.limits.max_ratio {
                return Err(limit_error(format!(
                    "the data expands more than {}:1 (possible archive bomb)",
                    self.limits.max_ratio
                )));
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for Guard<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            return Err(cancelled_error());
        }
        let n = self.inner.read(buf)?;
        self.produced += n as u64;
        self.check()?;
        Ok(n)
    }
}

/// Fails with [`cancelled_error`] once the borrowed flag is set.
pub(crate) struct CancelRead<'a, R> {
    pub inner: R,
    pub cancel: &'a AtomicBool,
}

impl<R: Read> Read for CancelRead<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(cancelled_error());
        }
        self.inner.read(buf)
    }
}

impl<R: io::Seek> io::Seek for CancelRead<'_, R> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// Reads exactly the declared size of an entry, then checks its CRC-32
/// when one is given: more data than declared, less data, or a wrong
/// checksum is an error.
pub(crate) struct Exact<R> {
    inner: R,
    remaining: u64,
    crc: Option<(crc32fast::Hasher, u32)>,
    done: bool,
}

impl<R> Exact<R> {
    pub fn new(inner: R, size: u64, crc: Option<u32>) -> Exact<R> {
        Exact {
            inner,
            remaining: size,
            crc: crc.map(|c| (crc32fast::Hasher::new(), c)),
            done: false,
        }
    }
}

impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? != 0 {
                return Err(limit_error(
                    "the entry holds more data than its declared size",
                ));
            }
            self.done = true;
            if let Some((hasher, want)) = self.crc.take()
                && hasher.finalize() != want
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the entry's checksum does not match (corrupt archive)",
                ));
            }
            return Ok(0);
        }
        let cap = buf
            .len()
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..cap])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the entry's data ends early (truncated archive)",
            ));
        }
        self.remaining -= n as u64;
        if let Some((hasher, _)) = self.crc.as_mut() {
            hasher.update(&buf[..n]);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_stops_at_the_total_limit() {
        let limits = Limits {
            max_total: 10,
            ..Limits::default()
        };
        let mut g = Guard::new(&[0u8; 100][..], None, limits);
        let err = io::copy(&mut g, &mut io::sink()).unwrap_err();
        assert!(is_limit_error(&err));
    }

    #[test]
    fn guard_stops_at_the_ratio() {
        let limits = Limits {
            max_ratio: 2,
            ratio_grace: 10,
            ..Limits::default()
        };
        let input = Arc::new(AtomicU64::new(5));
        let mut g = Guard::new(&[0u8; 100][..], Some(input), limits);
        let err = io::copy(&mut g, &mut io::sink()).unwrap_err();
        assert!(is_limit_error(&err));
    }

    #[test]
    fn exact_checks_size_and_crc() {
        let data = b"hello";
        let crc = crc32fast::hash(data);
        let mut ok = Vec::new();
        Exact::new(&data[..], 5, Some(crc))
            .read_to_end(&mut ok)
            .unwrap();
        assert_eq!(ok, data);
        assert!(
            Exact::new(&data[..], 4, None)
                .read_to_end(&mut Vec::new())
                .is_err()
        );
        assert!(
            Exact::new(&data[..], 6, None)
                .read_to_end(&mut Vec::new())
                .is_err()
        );
        assert!(
            Exact::new(&data[..], 5, Some(crc ^ 1))
                .read_to_end(&mut Vec::new())
                .is_err()
        );
    }
}
