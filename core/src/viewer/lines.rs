//! Line geometry over the byte stream, computed with bounded scans only.
//!
//! A *row* (logical, before wrapping) starts at the data start, right after a
//! newline code unit, or at a *soft break*. Soft breaks bound how much of a
//! single huge line is ever read: for every multiple `B` of `cap` past the
//! data start, if the `cap` bytes before `B` hold no newline, a row break is
//! placed at `B`, moved back onto a character boundary. Ordinary lines
//! (shorter than `cap`) are therefore never split, rows are at most
//! `2 * cap` bytes, and the row containing any offset is found by scanning at
//! most `2 * cap` bytes backwards, so nothing here depends on the file size.

use super::Encoding;
use super::source::{BLOCK, Source};
use std::io;

/// How the byte stream is cut into rows.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextFormat {
    pub(super) enc: Encoding,
    /// First byte after the BOM.
    pub(super) ds: u64,
    /// Soft-break spacing; a multiple of 2.
    pub(super) cap: u64,
}

impl TextFormat {
    /// Bytes per code unit.
    pub(super) fn unit(&self) -> u64 {
        match self.enc {
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            Encoding::Utf8 | Encoding::Utf8Bom => 1,
        }
    }

    /// Rounds `off` down onto a code-unit boundary at or after the data start.
    pub(super) fn align_down(&self, off: u64) -> u64 {
        let off = off.max(self.ds);
        off - (off - self.ds) % self.unit()
    }

    /// Rounds `off` up onto a code-unit boundary at or after the data start.
    pub(super) fn align_up(&self, off: u64) -> u64 {
        let off = off.max(self.ds);
        let rem = (off - self.ds) % self.unit();
        if rem == 0 {
            off
        } else {
            off + (self.unit() - rem)
        }
    }

    /// Code unit stored in `bytes[i..i + unit]`.
    pub(super) fn unit_at(&self, bytes: &[u8], i: usize) -> Option<u16> {
        match self.enc {
            Encoding::Utf8 | Encoding::Utf8Bom => bytes.get(i).map(|&b| u16::from(b)),
            Encoding::Utf16Le => Some(u16::from_le_bytes([*bytes.get(i)?, *bytes.get(i + 1)?])),
            Encoding::Utf16Be => Some(u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?])),
        }
    }
}

/// Extent of one row: displayable content `[start, content_end)`, and where
/// the next row starts (after the newline, or equal to `content_end` for a
/// soft break / EOF).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RowBounds {
    pub(super) content_end: u64,
    pub(super) next: u64,
}

/// Row-geometry queries over a [`Source`].
pub(super) struct Lines<'a> {
    pub(super) src: &'a mut Source,
    pub(super) fmt: TextFormat,
}

impl Lines<'_> {
    /// First newline unit starting in `[from, to)` (whole unit before `to`).
    pub(super) fn find_nl_forward(&mut self, from: u64, to: u64) -> io::Result<Option<u64>> {
        let fmt = self.fmt;
        let unit = fmt.unit() as usize;
        let to = to.min(self.src.len());
        let mut pos = fmt.align_up(from);
        while pos < to {
            let bstart = pos - pos % BLOCK;
            let block = self.src.block(pos / BLOCK)?;
            let lo = (pos - bstart) as usize;
            let hi = (block.len() as u64).min(to - bstart) as usize;
            if hi <= lo {
                return Ok(None);
            }
            if unit == 1 {
                if let Some(i) = block[lo..hi].iter().position(|&b| b == b'\n') {
                    return Ok(Some(bstart + (lo + i) as u64));
                }
            } else {
                let mut i = lo;
                while i + unit <= hi {
                    if fmt.unit_at(block, i) == Some(0x0A) {
                        return Ok(Some(bstart + i as u64));
                    }
                    i += unit;
                }
            }
            pos = bstart + hi as u64;
        }
        Ok(None)
    }

    /// Last newline unit `n` with `from <= n` and `n + unit <= to`.
    pub(super) fn find_nl_backward(&mut self, from: u64, to: u64) -> io::Result<Option<u64>> {
        let fmt = self.fmt;
        let unit = fmt.unit();
        let from = fmt.align_up(from);
        let to = to.min(self.src.len());
        if to < from + unit {
            return Ok(None);
        }
        // Highest candidate unit start.
        let mut cand = fmt.align_down(to - unit);
        loop {
            let bstart = cand - cand % BLOCK;
            let block = self.src.block(cand / BLOCK)?;
            let lo = from.max(bstart) - bstart;
            let hi = cand - bstart;
            if (block.len() as u64) < hi + unit {
                return Ok(None);
            }
            if unit == 1 {
                if let Some(i) = block[lo as usize..=hi as usize]
                    .iter()
                    .rposition(|&b| b == b'\n')
                {
                    return Ok(Some(bstart + lo + i as u64));
                }
            } else {
                let mut i = hi;
                loop {
                    if fmt.unit_at(block, i as usize) == Some(0x0A) {
                        return Ok(Some(bstart + i));
                    }
                    if i < lo + unit {
                        break;
                    }
                    i -= unit;
                }
            }
            if bstart <= from || bstart < unit {
                return Ok(None);
            }
            cand = bstart - unit;
        }
    }

    /// Moves a soft-break candidate back onto a character boundary.
    fn adjust(&mut self, b: u64) -> io::Result<u64> {
        match self.fmt.enc {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                let mut x = b;
                for _ in 0..3 {
                    match self.src.byte(x)? {
                        Some(byte) if byte & 0xC0 == 0x80 => x -= 1,
                        _ => return Ok(x),
                    }
                }
                Ok(match self.src.byte(x)? {
                    Some(byte) if byte & 0xC0 == 0x80 => b,
                    _ => x,
                })
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let bytes = self.src.read(b, b + 2)?;
                Ok(match self.fmt.unit_at(&bytes, 0) {
                    Some(0xDC00..=0xDFFF) => b - 2,
                    _ => b,
                })
            }
        }
    }

    /// Whether the multiple-of-cap offset `b` is a soft break.
    fn qualifies(&mut self, b: u64) -> io::Result<bool> {
        let cap = self.fmt.cap;
        Ok(b > self.fmt.ds && b < self.src.len() && self.find_nl_backward(b - cap, b)?.is_none())
    }

    /// Bounds of the row starting at `pos` (which must be a row start).
    pub(super) fn row_bounds(&mut self, pos: u64) -> io::Result<RowBounds> {
        let fmt = self.fmt;
        let (cap, ds, len, unit) = (fmt.cap, fmt.ds, self.src.len(), fmt.unit());
        let hard = |n: u64| RowBounds {
            content_end: n,
            next: n + unit,
        };
        let soft = |b: u64| RowBounds {
            content_end: b,
            next: b,
        };
        let eof = RowBounds {
            content_end: len,
            next: len,
        };
        let mut b1 = ds + ((pos - ds) / cap + 1) * cap;
        if b1 < len && self.adjust(b1)? <= pos {
            b1 += cap;
        }
        let nl = self.find_nl_forward(pos, b1.saturating_add(cap))?;
        if let Some(n) = nl
            && n < b1
        {
            return Ok(hard(n));
        }
        if b1 >= len {
            return Ok(eof);
        }
        if self.find_nl_backward(b1 - cap, pos)?.is_none() {
            return Ok(soft(self.adjust(b1)?));
        }
        if let Some(n) = nl {
            return Ok(hard(n));
        }
        let b2 = b1 + cap;
        if b2 < len {
            Ok(soft(self.adjust(b2)?))
        } else {
            Ok(eof)
        }
    }

    /// Start of the row containing `p` (`ds <= p < len`).
    pub(super) fn start_at_or_before(&mut self, p: u64) -> io::Result<u64> {
        let fmt = self.fmt;
        let (cap, ds) = (fmt.cap, fmt.ds);
        let p = fmt.align_down(p);
        if p <= ds {
            return Ok(ds);
        }
        let lo = p.saturating_sub(2 * cap + 8).max(ds);
        let mut best = match self.find_nl_backward(lo, p)? {
            Some(n) => Some(n + fmt.unit()),
            None if lo == ds => Some(ds),
            None => None,
        };
        let bk = ds + ((p - ds) / cap) * cap;
        for b in [bk, bk + cap] {
            if self.qualifies(b)? {
                let a = self.adjust(b)?;
                if a <= p && best.is_none_or(|h| a > h) {
                    best = Some(a);
                }
            }
        }
        Ok(best.unwrap_or(ds))
    }

    /// Start of the last row, or the data start for an empty text.
    pub(super) fn last_row_start(&mut self) -> io::Result<u64> {
        let len = self.src.len();
        if len <= self.fmt.ds {
            return Ok(self.fmt.ds);
        }
        self.start_at_or_before(len - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::io::Write;

    fn source(bytes: &[u8]) -> Source {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(bytes).unwrap();
        Source::new(f, bytes.len() as u64)
    }

    fn rows_forward(lines: &mut Lines<'_>) -> Vec<u64> {
        let len = lines.src.len();
        let mut out = Vec::new();
        let mut pos = lines.fmt.ds;
        while pos < len {
            out.push(pos);
            let b = lines.row_bounds(pos).unwrap();
            assert!(b.next > pos, "row at {pos} does not advance");
            assert!(b.next - pos <= 2 * lines.fmt.cap + lines.fmt.unit());
            pos = b.next;
        }
        out
    }

    proptest! {
        /// Walking rows forward from the start, and locating the row of every
        /// offset with the bounded backward scan, agree on all row starts.
        #[test]
        fn forward_and_backward_geometry_agree(
            bytes in proptest::collection::vec(
                prop_oneof![Just(b'\n'), Just(b'a'), Just(0xC3u8), Just(0xA9u8), Just(0xE2u8)],
                0..300,
            ),
            cap in prop_oneof![Just(8u64), Just(16u64)],
        ) {
            let mut src = source(&bytes);
            let fmt = TextFormat { enc: Encoding::Utf8, ds: 0, cap };
            let mut lines = Lines { src: &mut src, fmt };
            let starts = rows_forward(&mut lines);
            for p in 0..bytes.len() as u64 {
                let expected = *starts.iter().rev().find(|&&s| s <= p).unwrap();
                prop_assert_eq!(lines.start_at_or_before(p).unwrap(), expected, "offset {}", p);
            }
        }

        /// Same agreement for UTF-16LE, including surrogate pairs at soft breaks.
        #[test]
        fn utf16_geometry_agrees(
            units in proptest::collection::vec(
                prop_oneof![Just(0x0Au16), Just(0x61), Just(0xD83D), Just(0xDE00)],
                0..150,
            ),
        ) {
            let mut bytes = vec![0xFF, 0xFE];
            for u in &units {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            let mut src = source(&bytes);
            let fmt = TextFormat { enc: Encoding::Utf16Le, ds: 2, cap: 8 };
            let mut lines = Lines { src: &mut src, fmt };
            let starts = rows_forward(&mut lines);
            for p in (2..bytes.len() as u64).step_by(2) {
                let expected = *starts.iter().rev().find(|&&s| s <= p).unwrap();
                prop_assert_eq!(lines.start_at_or_before(p).unwrap(), expected, "offset {}", p);
            }
        }
    }

    #[test]
    fn short_lines_are_never_soft_split() {
        let text = b"0123456\n0123456\n0123456\n";
        let mut src = source(text);
        let fmt = TextFormat {
            enc: Encoding::Utf8,
            ds: 0,
            cap: 8,
        };
        let mut lines = Lines { src: &mut src, fmt };
        assert_eq!(rows_forward(&mut lines), vec![0, 8, 16]);
    }

    #[test]
    fn soft_breaks_land_on_char_boundaries() {
        // 17 bytes; offset 8 falls on the A9 of "é" (C3 A9) and moves back to 7.
        let text = "aaaaaaaéaaaaaaaa".as_bytes();
        let mut src = source(text);
        let fmt = TextFormat {
            enc: Encoding::Utf8,
            ds: 0,
            cap: 8,
        };
        let mut lines = Lines { src: &mut src, fmt };
        assert_eq!(rows_forward(&mut lines), vec![0, 7, 16]);
    }
}
