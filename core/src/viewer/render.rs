//! Decoding rows into display cells, and laying cells out into screen rows.

use super::Encoding;
use super::syntax::{LineRoles, SyntaxRole};
use std::ops::Range;

/// Tab stops every this many columns.
pub(super) const TAB_WIDTH: usize = 8;

/// Terminal column width of `c` after control characters have been mapped by
/// the viewer: 0 for combining marks and zero-width format characters, 2 for
/// East Asian wide/fullwidth characters and emoji, 1 otherwise (UAX #11 via
/// `unicode-width`). This is the single place that decides widths.
pub fn display_width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
}

/// Maps characters that would corrupt or vanish on a terminal to visible
/// one-column glyphs: C0 controls (except tab, which is expanded) become the
/// Unicode Control Pictures `␀`..`␟`, DEL becomes `␡`, and C1 controls
/// (U+0080..U+009F) become `␦`.
pub(super) fn visible_char(c: char) -> char {
    match u32::from(c) {
        cp @ 0x00..=0x1F => char::from_u32(0x2400 + cp).unwrap_or('\u{FFFD}'),
        0x7F => '\u{2421}',
        0x80..=0x9F => '\u{2426}',
        _ => c,
    }
}

/// One displayed character: the file offset it came from, the glyph, its width.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cell {
    pub(super) off: u64,
    pub(super) ch: char,
    pub(super) width: usize,
}

/// Decodes `bytes` (file offset `base`) into cells, expanding tabs relative to
/// the row start and mapping controls. Stops once `col_limit` columns are
/// filled, when given. Returns whether any byte sequence was undecodable
/// (rendered as U+FFFD).
pub(super) fn decode_cells(
    enc: Encoding,
    bytes: &[u8],
    base: u64,
    col_limit: Option<usize>,
    out: &mut Vec<Cell>,
) -> bool {
    let mut col = 0usize;
    let mut push = |off: u64, c: char| -> bool {
        if col_limit.is_some_and(|lim| col >= lim) {
            return false;
        }
        if c == '\t' {
            let n = TAB_WIDTH - col % TAB_WIDTH;
            for _ in 0..n {
                out.push(Cell {
                    off,
                    ch: ' ',
                    width: 1,
                });
            }
            col += n;
        } else {
            let ch = visible_char(c);
            let width = display_width(ch);
            out.push(Cell { off, ch, width });
            col += width;
        }
        true
    };
    match enc {
        Encoding::Utf8 | Encoding::Utf8Bom => decode_utf8(bytes, base, &mut push),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            decode_utf16(enc == Encoding::Utf16Be, bytes, base, &mut push)
        }
    }
}

pub(super) fn decode_utf8(
    bytes: &[u8],
    base: u64,
    push: &mut impl FnMut(u64, char) -> bool,
) -> bool {
    let mut lossy = false;
    let mut i = 0;
    while i < bytes.len() {
        let (valid, bad) = match std::str::from_utf8(&bytes[i..]) {
            Ok(s) => (s, None),
            Err(e) => {
                let valid = std::str::from_utf8(&bytes[i..i + e.valid_up_to()]).unwrap_or_default();
                (
                    valid,
                    Some(e.error_len().unwrap_or(bytes.len() - i - e.valid_up_to())),
                )
            }
        };
        for (j, c) in valid.char_indices() {
            if !push(base + (i + j) as u64, c) {
                return lossy;
            }
        }
        i += valid.len();
        match bad {
            None => break,
            Some(n) => {
                lossy = true;
                if !push(base + i as u64, '\u{FFFD}') {
                    return lossy;
                }
                i += n.max(1);
            }
        }
    }
    lossy
}

pub(super) fn decode_utf16(
    big_endian: bool,
    bytes: &[u8],
    base: u64,
    push: &mut impl FnMut(u64, char) -> bool,
) -> bool {
    let mut lossy = false;
    #[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
    let pairs = bytes.chunks_exact(2);
    let stray = !pairs.remainder().is_empty();
    let units = pairs.map(|p| {
        if big_endian {
            u16::from_be_bytes([p[0], p[1]])
        } else {
            u16::from_le_bytes([p[0], p[1]])
        }
    });
    let mut off = base;
    for r in char::decode_utf16(units) {
        let (c, n) = match r {
            Ok(c) => (c, c.len_utf16() as u64 * 2),
            Err(_) => {
                lossy = true;
                ('\u{FFFD}', 2)
            }
        };
        if !push(off, c) {
            return lossy;
        }
        off += n;
    }
    if stray {
        lossy = true;
        push(off, '\u{FFFD}');
    }
    lossy
}

/// Text, search highlight and syntax roles produced for one screen row.
pub(super) struct Laid {
    pub(super) text: String,
    pub(super) highlight: Option<Range<usize>>,
    pub(super) styles: Vec<(Range<usize>, SyntaxRole)>,
}

/// Builds the text for `cells`, tracking the byte range of cells whose source
/// offset falls in `mark` and the byte ranges of each syntax role.
struct Builder<'a> {
    text: String,
    mark: Option<&'a Range<u64>>,
    hl: Option<Range<usize>>,
    roles: Option<&'a LineRoles>,
    styles: Vec<(Range<usize>, SyntaxRole)>,
}

impl<'a> Builder<'a> {
    fn new(mark: Option<&'a Range<u64>>, roles: Option<&'a LineRoles>) -> Self {
        Self {
            text: String::new(),
            mark,
            hl: None,
            roles,
            styles: Vec::new(),
        }
    }

    fn push(&mut self, ch: char, off: u64) {
        let start = self.text.len();
        self.text.push(ch);
        let end = self.text.len();
        if self.mark.is_some_and(|m| m.contains(&off)) {
            self.hl = Some(self.hl.as_ref().map_or(start..end, |h| h.start..end));
        }
        if let Some(role) = self.roles.and_then(|r| r.role_at(off)) {
            match self.styles.last_mut() {
                Some((range, last)) if *last == role && range.end == start => range.end = end,
                _ => self.styles.push((start..end, role)),
            }
        }
    }

    fn finish(self) -> Laid {
        Laid {
            text: self.text,
            highlight: self.hl,
            styles: self.styles,
        }
    }
}

/// Lays out the columns `[left, left + width)` of an unwrapped row. A wide
/// character cut by either edge shows as spaces for its visible half.
pub(super) fn window(
    cells: &[Cell],
    left: usize,
    width: usize,
    mark: Option<&Range<u64>>,
    roles: Option<&LineRoles>,
) -> Laid {
    let mut b = Builder::new(mark, roles);
    let right = left + width;
    let mut col = 0usize;
    let mut base_shown = false;
    for cell in cells {
        if cell.width == 0 {
            if base_shown {
                b.push(cell.ch, cell.off);
            }
            continue;
        }
        let end = col + cell.width;
        if end <= left {
            base_shown = false;
        } else if col >= right {
            break;
        } else if col >= left && end <= right {
            b.push(cell.ch, cell.off);
            base_shown = true;
        } else {
            for _ in col.max(left)..end.min(right) {
                b.push(' ', cell.off);
            }
            base_shown = false;
        }
        col = end;
    }
    b.finish()
}

/// Splits `cells` into screen rows of at most `width` columns, returning the
/// index of the first cell of each row (always at least one row). A character
/// wider than `width` still gets a row of its own.
pub(super) fn wrap_points(cells: &[Cell], width: usize) -> Vec<usize> {
    let mut points = vec![0];
    let mut col = 0usize;
    for (i, cell) in cells.iter().enumerate() {
        if cell.width > 0 && col > 0 && col + cell.width > width {
            points.push(i);
            col = 0;
        }
        col += cell.width;
    }
    points
}

/// Text of the wrapped row made of `cells`.
pub(super) fn wrapped_row(
    cells: &[Cell],
    mark: Option<&Range<u64>>,
    roles: Option<&LineRoles>,
) -> Laid {
    let mut b = Builder::new(mark, roles);
    for cell in cells {
        b.push(cell.ch, cell.off);
    }
    b.finish()
}

/// Bytes shown per hex row.
pub(super) const HEX_ROW: u64 = 16;

/// Formats one hex row: `OFFSET: hh hh .. hh  hh .. hh  ASCII`, with an extra
/// space after the eighth pair, missing bytes past EOF blanked, and bytes
/// outside printable ASCII shown as `.` in the gutter. The highlight covers the
/// hex pairs of marked bytes.
pub(super) fn hex_row(off: u64, bytes: &[u8], digits: usize, mark: Option<&Range<u64>>) -> Laid {
    use std::fmt::Write;
    let mut text = String::with_capacity(digits + 2 + 50 + 16);
    let _ = write!(text, "{off:0digits$X}:");
    let mut hl: Option<Range<usize>> = None;
    for i in 0..HEX_ROW as usize {
        text.push(' ');
        if i == 8 {
            text.push(' ');
        }
        let start = text.len();
        match bytes.get(i) {
            Some(b) => {
                let _ = write!(text, "{b:02X}");
            }
            None => text.push_str("  "),
        }
        if i < bytes.len() && mark.is_some_and(|m| m.contains(&(off + i as u64))) {
            let end = text.len();
            hl = Some(hl.map_or(start..end, |h| h.start..end));
        }
    }
    text.push_str("  ");
    text.extend(bytes.iter().map(|&b| {
        if (0x20..0x7F).contains(&b) {
            b as char
        } else {
            '.'
        }
    }));
    Laid {
        text,
        highlight: hl,
        styles: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(s: &str) -> Vec<Cell> {
        let mut out = Vec::new();
        decode_cells(Encoding::Utf8, s.as_bytes(), 0, None, &mut out);
        out
    }

    #[test]
    fn widths() {
        assert_eq!(display_width('a'), 1);
        assert_eq!(display_width('中'), 2);
        assert_eq!(display_width('\u{0301}'), 0);
        assert_eq!(display_width('😀'), 2);
    }

    #[test]
    fn wide_char_cut_by_window_edges_becomes_spaces() {
        let c = cells("a中b");
        assert_eq!(window(&c, 2, 10, None, None).text, " b");
        assert_eq!(window(&c, 0, 2, None, None).text, "a ");
    }

    #[test]
    fn combining_mark_follows_its_base() {
        let c = cells("e\u{0301}x");
        assert_eq!(window(&c, 0, 10, None, None).text, "e\u{0301}x");
        assert_eq!(window(&c, 1, 10, None, None).text, "x");
    }

    #[test]
    fn wrap_never_produces_empty_rows_for_narrow_width() {
        let c = cells("中中");
        assert_eq!(wrap_points(&c, 1), vec![0, 1]);
    }
}
