//! Streaming search over the file in fixed-size windows.

use super::lines::TextFormat;
use super::source::Source;
use super::{Direction, Encoding, FileViewer, SearchHit, SearchQuery, ViewMode};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

impl FileViewer {
    /// Searches from just after the start of the current match (forward;
    /// overlapping matches are not skipped) or just before it (backward), or,
    /// with no current match, from the top row (forward: matches starting at
    /// or after it; backward: matches starting before it). Wraps around once.
    /// On a hit the match becomes the current match and is scrolled into
    /// view. An empty query finds nothing. Returns `ErrorKind::Interrupted`
    /// once `cancel` is set (checked between [`SEARCH_CHUNK`] windows).
    ///
    /// This reads up to the whole file on the calling thread; interactive
    /// callers use [`search_task`](Self::search_task).
    pub fn search(
        &mut self,
        query: &SearchQuery,
        direction: Direction,
        cancel: &AtomicBool,
    ) -> io::Result<Option<SearchHit>> {
        let Some(needle) = Needle::new(query, self.fmt) else {
            return Ok(None);
        };
        let start = self.search_start(&needle, direction);
        let scanned = AtomicU64::new(0);
        let hit = needle.search(&mut self.src, start, direction, cancel, &scanned)?;
        if let Some(hit) = hit {
            self.apply_hit(&hit)?;
        }
        Ok(hit)
    }

    /// Makes `hit` (from [`search`](Self::search) or a
    /// [`SearchTask`](super::SearchTask)) the current match and scrolls it
    /// into view.
    pub fn apply_hit(&mut self, hit: &SearchHit) -> io::Result<()> {
        self.current = Some((hit.offset, hit.len));
        self.reveal(hit.offset)
    }

    /// Where a search in `direction` begins, per [`search`](Self::search).
    pub(super) fn search_start(&self, needle: &Needle, direction: Direction) -> u64 {
        let current = self.current.map(|(off, _)| off);
        match direction {
            Direction::Forward => needle.align_up(current.map_or(self.top.line, |off| off + 1)),
            Direction::Backward => needle.align_up(current.unwrap_or(self.top.line)),
        }
    }

    fn offset_on_screen(&self, off: u64) -> bool {
        self.screen.is_some_and(|s| {
            s.top == self.top && s.mode == self.mode && (s.first..s.end).contains(&off)
        })
    }

    /// Scrolls so `off` is on screen, horizontally too when not wrapping.
    fn reveal(&mut self, off: u64) -> io::Result<()> {
        if !self.offset_on_screen(off) {
            self.top = self.pos_for_offset(off)?;
        }
        if self.mode == (ViewMode::Text { wrap: false }) && self.last_width > 0 {
            let row = self.lines().start_at_or_before(off)?;
            let (cells, _, _) = self.row_cells(row, None)?;
            let col: usize = cells
                .iter()
                .take_while(|c| c.off < off)
                .map(|c| c.width)
                .sum();
            let width = usize::from(self.last_width);
            if col < self.left_col || col >= self.left_col + width {
                self.left_col = col.saturating_sub(width / 4);
            }
        }
        Ok(())
    }
}

/// Candidate match starts examined per streamed window.
pub const SEARCH_CHUNK: u64 = 1024 * 1024;
/// Extra bytes read on each side of a window so whole-word checks can decode
/// the neighbouring character (a UTF-8 char or UTF-16 surrogate pair is ≤ 4 bytes).
const CONTEXT: u64 = 4;

/// A query compiled against the file's encoding: a sequence of code units
/// (bytes for UTF-8 and raw hex, `u16` for UTF-16), already case-folded.
pub(super) struct Needle {
    units: Vec<u16>,
    fmt: TextFormat,
    fold: bool,
    whole_words: bool,
}

impl Needle {
    /// Compiles `query`; `None` for an empty query. Hex queries search raw
    /// bytes from offset 0 and ignore the case and whole-word flags.
    pub(super) fn new(query: &SearchQuery, fmt: TextFormat) -> Option<Self> {
        let needle = if let Some(hex) = &query.hex_bytes {
            Self {
                units: hex.iter().map(|&b| u16::from(b)).collect(),
                fmt: TextFormat {
                    enc: Encoding::Utf8,
                    ds: 0,
                    cap: fmt.cap,
                },
                fold: false,
                whole_words: false,
            }
        } else {
            let fold = !query.case_sensitive;
            let units: Vec<u16> = match fmt.enc {
                Encoding::Utf8 | Encoding::Utf8Bom => query.text.bytes().map(u16::from).collect(),
                Encoding::Utf16Le | Encoding::Utf16Be => query.text.encode_utf16().collect(),
            };
            Self {
                units: units
                    .into_iter()
                    .map(|u| if fold { fold_unit(u) } else { u })
                    .collect(),
                fmt,
                fold,
                whole_words: query.whole_words,
            }
        };
        (!needle.units.is_empty()).then_some(needle)
    }

    /// Length of a match in bytes.
    pub(super) fn byte_len(&self) -> u64 {
        self.units.len() as u64 * self.fmt.unit()
    }

    /// Lowest offset a match may start at.
    pub(super) fn lowest(&self) -> u64 {
        self.fmt.ds
    }

    /// Aligns `off` onto a position a match could start at.
    pub(super) fn align_up(&self, off: u64) -> u64 {
        self.fmt.align_up(off)
    }

    /// Finds the next match from `start` (see [`FileViewer::search`]),
    /// wrapping around once. `scanned` counts the bytes examined.
    pub(super) fn search(
        &self,
        src: &mut Source,
        start: u64,
        direction: Direction,
        cancel: &AtomicBool,
        scanned: &AtomicU64,
    ) -> io::Result<Option<SearchHit>> {
        let (lo, end) = (self.lowest(), u64::MAX);
        let (first, second) = match direction {
            Direction::Forward => ((start, end), (lo, start)),
            Direction::Backward => ((lo, start), (start, end)),
        };
        let found = match self.find(src, first.0, first.1, direction, cancel, scanned)? {
            Some(off) => Some((off, false)),
            None => self
                .find(src, second.0, second.1, direction, cancel, scanned)?
                .map(|off| (off, true)),
        };
        Ok(found.map(|(offset, wrapped)| SearchHit {
            offset,
            len: self.byte_len() as usize,
            wrapped,
        }))
    }

    /// Finds the first (`Forward`) or last (`Backward`) match whose start lies
    /// in `[from, to)`. Returns `ErrorKind::Interrupted` once `cancel` is set.
    fn find(
        &self,
        src: &mut Source,
        from: u64,
        to: u64,
        dir: Direction,
        cancel: &AtomicBool,
        scanned: &AtomicU64,
    ) -> io::Result<Option<u64>> {
        let unit = self.fmt.unit();
        let from = self.fmt.align_up(from);
        let to = to.min((src.len() + unit).saturating_sub(self.byte_len()));
        if from >= to {
            return Ok(None);
        }
        let mut buf = Vec::new();
        let mut lo = from;
        let mut hi = to;
        while lo < hi {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "search cancelled",
                ));
            }
            // `from` is aligned and the chunk size is even, so both window
            // edges stay aligned.
            let (cs, ce) = match dir {
                Direction::Forward => (lo, hi.min(lo.saturating_add(SEARCH_CHUNK))),
                Direction::Backward => (lo.max(hi.saturating_sub(SEARCH_CHUNK)), hi),
            };
            let cs = self.fmt.align_up(cs);
            let rs = cs.saturating_sub(CONTEXT);
            let re = ce.saturating_add(self.byte_len() + CONTEXT).min(src.len());
            buf.resize((re - rs) as usize, 0);
            let n = src.read_uncached(rs, &mut buf)?;
            buf.truncate(n);
            let count = (ce - cs).div_ceil(unit);
            let at = |k: u64| cs + k * unit;
            let found = match dir {
                Direction::Forward => (0..count).map(at).find(|&p| self.matches_at(&buf, rs, p)),
                Direction::Backward => (0..count)
                    .rev()
                    .map(at)
                    .find(|&p| self.matches_at(&buf, rs, p)),
            };
            scanned.fetch_add(ce - cs, Ordering::Relaxed);
            if found.is_some() {
                return Ok(found);
            }
            match dir {
                Direction::Forward => lo = ce,
                Direction::Backward => hi = cs,
            }
        }
        Ok(None)
    }

    /// Whether a match starts at file offset `p`; `buf` holds bytes from `rs`.
    fn matches_at(&self, buf: &[u8], rs: u64, p: u64) -> bool {
        let unit = self.fmt.unit() as usize;
        let i = (p - rs) as usize;
        if i + self.units.len() * unit > buf.len() {
            return false;
        }
        let hit = self.units.iter().enumerate().all(|(k, &want)| {
            self.fmt
                .unit_at(buf, i + k * unit)
                .is_some_and(|u| (if self.fold { fold_unit(u) } else { u }) == want)
        });
        if !hit || !self.whole_words {
            return hit;
        }
        let before = if p <= self.fmt.ds {
            None
        } else {
            self.char_before(buf, i)
        };
        let after = self.char_at(buf, i + self.units.len() * unit);
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    }

    /// Character ending right before `buf[i]`, if it decodes.
    fn char_before(&self, buf: &[u8], i: usize) -> Option<char> {
        match self.fmt.enc {
            Encoding::Utf8 | Encoding::Utf8Bom => (1..=4.min(i)).find_map(|k| {
                let s = std::str::from_utf8(&buf[i - k..i]).ok()?;
                let mut chars = s.chars();
                let c = chars.next()?;
                chars.next().is_none().then_some(c)
            }),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let last = self.fmt.unit_at(buf, i.checked_sub(2)?)?;
                if (0xDC00..=0xDFFF).contains(&last) {
                    let first = self.fmt.unit_at(buf, i.checked_sub(4)?)?;
                    char::decode_utf16([first, last]).next()?.ok()
                } else {
                    char::from_u32(u32::from(last))
                }
            }
        }
    }

    /// Character starting at `buf[i]`, if it decodes.
    fn char_at(&self, buf: &[u8], i: usize) -> Option<char> {
        match self.fmt.enc {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                let tail = buf.get(i..(i + 4).min(buf.len()))?;
                let valid = match std::str::from_utf8(tail) {
                    Ok(s) => s,
                    Err(e) => std::str::from_utf8(&tail[..e.valid_up_to()]).ok()?,
                };
                valid.chars().next()
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let first = self.fmt.unit_at(buf, i)?;
                let second = self.fmt.unit_at(buf, i + 2).unwrap_or(0);
                char::decode_utf16([first, second]).next()?.ok()
            }
        }
    }
}

/// ASCII-only case folding: `A`..`Z` map to `a`..`z`; every other code unit
/// (including all non-ASCII letters) is compared exactly.
fn fold_unit(u: u16) -> u16 {
    if (0x41..=0x5A).contains(&u) {
        u + 0x20
    } else {
        u
    }
}

/// Word characters for whole-word search: Unicode alphanumerics and `_`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
