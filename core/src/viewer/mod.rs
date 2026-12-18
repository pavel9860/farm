//! F3 file viewer (VWR-001/VWR-002): pages through files of any size while
//! holding only the file handle, a 2 MiB block cache and per-row buffers.
//!
//! Positions are byte offsets. `top` is always the start of a logical row
//! (see [`LINE_CAP`] for how over-long lines are split) or, in hex mode, a
//! multiple of 16; in wrap mode a screen-row index within that logical row
//! is kept alongside it. Every navigation primitive scans a bounded number of
//! bytes around the target, so `end()` and `goto_percent()` cost the same on
//! a 5 GiB file as on a 5 KiB one.

mod lines;
mod nav;
mod render;
mod search;
mod source;
mod styled;
mod syntax;
mod task;

pub use render::display_width;
pub use search::SEARCH_CHUNK;
pub use syntax::{
    CHECKPOINT_ROWS, MAX_CATCHUP, MAX_CHECKPOINTS, MAX_LINE, RESYNC_BYTES, SyntaxRole,
    SyntaxStatus, role_for_scope,
};
pub(crate) use syntax::{detect as detect_grammar, syntax_set};
pub use task::{SearchOutcome, SearchTask};

use lines::{Lines, TextFormat};
use render::{Cell, HEX_ROW};
use source::Source;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::Path;
use styled::Syntax;

/// Lines longer than this many bytes are shown as several rows. Every
/// multiple of `LINE_CAP` past the data start whose preceding `LINE_CAP`
/// bytes contain no newline becomes a row break (moved back onto a character
/// boundary), so a row is at most `2 * LINE_CAP` bytes and ordinary lines are
/// never split.
pub const LINE_CAP: u64 = 64 * 1024;

/// Bytes inspected at open time for a BOM and for NUL bytes.
pub const SNIFF_LEN: u64 = 8 * 1024;

/// Text encoding the viewer decodes with. Chosen from the BOM; files without
/// one are read as UTF-8, with undecodable bytes shown as U+FFFD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 without a BOM (also the fallback for unknown text).
    Utf8,
    /// UTF-8 with an `EF BB BF` BOM, which is skipped.
    Utf8Bom,
    /// UTF-16 little endian (`FF FE` BOM).
    Utf16Le,
    /// UTF-16 big endian (`FE FF` BOM).
    Utf16Be,
}

/// How the file is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Decoded text; long rows are either wrapped to the screen width or cut
    /// to a horizontally scrollable window.
    Text {
        /// Wrap rows to the screen width.
        wrap: bool,
    },
    /// 16 raw bytes per row: offset, hex pairs, ASCII gutter.
    Hex,
}

/// One rendered screen row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRow {
    /// File offset of the first byte shown on this row.
    pub offset: u64,
    /// Display text. Text mode: tabs expanded, controls made visible, sliced
    /// to the horizontal window or wrapped to the width. Hex mode: the
    /// formatted dump line.
    pub text: String,
    /// Some byte sequence on this row could not be decoded and shows as U+FFFD.
    pub lossy: bool,
    /// Byte range within `text` covering the current search match, if any of
    /// it is on this row.
    pub highlight: Option<Range<usize>>,
    /// Byte ranges within `text` with a syntax role, ascending and
    /// disjoint; empty when highlighting is off or not ready.
    pub styles: Vec<(Range<usize>, SyntaxRole)>,
}

/// Search direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Towards the end of the file.
    Forward,
    /// Towards the start of the file.
    Backward,
}

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Text, encoded in the file's encoding before matching.
    pub text: String,
    /// When false, ASCII letters match regardless of case; all other
    /// characters (including non-ASCII letters) must match exactly.
    pub case_sensitive: bool,
    /// Require that the characters right before and after the match are not
    /// word characters (Unicode alphanumerics or `_`).
    pub whole_words: bool,
    /// Raw bytes to find instead of `text`; searched from offset 0, case and
    /// whole-word flags ignored.
    pub hex_bytes: Option<Vec<u8>>,
}

/// A search result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchHit {
    /// File offset of the first byte of the match.
    pub offset: u64,
    /// Match length in bytes.
    pub len: usize,
    /// The search passed the end (forward) or start (backward) of the file
    /// and continued from the other side.
    pub wrapped: bool,
}

/// Screen position: a logical row start plus the wrapped screen row within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    line: u64,
    sub: usize,
}

/// What the last `visible()` call showed, for search visibility and follow.
#[derive(Debug, Clone, Copy)]
struct Screen {
    top: Pos,
    mode: ViewMode,
    first: u64,
    end: u64,
}

/// A read-only view of one file. See the module docs for the memory bound.
pub struct FileViewer {
    src: Source,
    fmt: TextFormat,
    mode: ViewMode,
    wrap: bool,
    top: Pos,
    left_col: usize,
    last_height: u16,
    last_width: u16,
    screen: Option<Screen>,
    screen_lossy: bool,
    current: Option<(u64, usize)>,
    follow: bool,
    /// File name, for choosing the grammar.
    name: String,
    syntax: Syntax,
    syntax_max: u64,
}

/// Furthest horizontal scroll: the widest a row can render (all tabs).
const MAX_LEFT_COL: usize = (2 * LINE_CAP as usize + 4) * render::TAB_WIDTH;

/// Encoding and data start implied by the first bytes of the file.
fn detect(head: &[u8]) -> (Encoding, u64) {
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (Encoding::Utf8Bom, 3)
    } else if head.starts_with(&[0xFF, 0xFE]) {
        (Encoding::Utf16Le, 2)
    } else if head.starts_with(&[0xFE, 0xFF]) {
        (Encoding::Utf16Be, 2)
    } else {
        (Encoding::Utf8, 0)
    }
}

impl FileViewer {
    /// Opens `path` for viewing. Reads only the first [`SNIFF_LEN`] bytes:
    /// a BOM selects the encoding, and a NUL byte in a non-UTF-16 file
    /// selects hex mode.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot view a directory",
            ));
        }
        let mut src = Source::new(file, meta.len());
        let head = src.read(0, SNIFF_LEN)?;
        let (enc, ds) = detect(&head);
        let binary = matches!(enc, Encoding::Utf8 | Encoding::Utf8Bom) && head.contains(&0);
        let mode = if binary {
            ViewMode::Hex
        } else {
            ViewMode::Text { wrap: false }
        };
        let top = Pos {
            line: if binary { 0 } else { ds },
            sub: 0,
        };
        Ok(Self {
            src,
            fmt: TextFormat {
                enc,
                ds,
                cap: LINE_CAP,
            },
            mode,
            wrap: false,
            top,
            left_col: 0,
            last_height: 0,
            last_width: 0,
            screen: None,
            screen_lossy: false,
            current: None,
            follow: false,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            syntax: Syntax::Off,
            syntax_max: u64::MAX,
        })
    }

    /// File length in bytes as of open or the last [`reload`](Self::reload).
    pub fn len(&self) -> u64 {
        self.src.len()
    }

    /// Whether the file is empty.
    pub fn is_empty(&self) -> bool {
        self.src.len() == 0
    }

    /// Encoding used to decode text.
    pub fn encoding(&self) -> Encoding {
        self.fmt.enc
    }

    /// Current presentation mode.
    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    /// Byte offset of the top row (a row start; in wrap mode, the start of the
    /// logical row whose wrapped part is at the top).
    pub fn top(&self) -> u64 {
        self.top.line
    }

    /// First display column shown when not wrapping.
    pub fn left_col(&self) -> usize {
        self.left_col
    }

    /// Whether some row on the last rendered screen had undecodable bytes.
    pub fn screen_lossy(&self) -> bool {
        self.screen_lossy
    }

    /// Whether follow (tail) mode is on.
    pub fn follow(&self) -> bool {
        self.follow
    }

    /// Offset and byte length of the last search hit, for highlighting.
    pub fn current_match(&self) -> Option<(u64, usize)> {
        self.current
    }

    /// Forgets the current match, so the next search starts from the top row
    /// (e.g. after the user navigates away from it).
    pub fn clear_match(&mut self) {
        self.current = None;
    }

    /// Switches mode, keeping the top row near the same offset.
    pub fn set_mode(&mut self, mode: ViewMode) -> io::Result<()> {
        if let ViewMode::Text { wrap } = mode {
            self.wrap = wrap;
            if wrap {
                self.left_col = 0;
            }
        }
        let anchor = self.top_offset()?;
        self.mode = mode;
        self.top = self.pos_for_offset(anchor)?;
        Ok(())
    }

    /// Toggles between text and hex, restoring the last text wrap setting.
    pub fn toggle_hex(&mut self) -> io::Result<()> {
        match self.mode {
            ViewMode::Hex => self.set_mode(ViewMode::Text { wrap: self.wrap }),
            ViewMode::Text { .. } => self.set_mode(ViewMode::Hex),
        }
    }

    /// Toggles wrapping. In hex mode only the setting restored by
    /// [`toggle_hex`](Self::toggle_hex) changes.
    pub fn toggle_wrap(&mut self) -> io::Result<()> {
        match self.mode {
            ViewMode::Text { wrap } => self.set_mode(ViewMode::Text { wrap: !wrap }),
            ViewMode::Hex => {
                self.wrap = !self.wrap;
                Ok(())
            }
        }
    }

    /// Scrolls horizontally by `n` columns (no effect while wrapping).
    pub fn scroll_cols(&mut self, n: i64) {
        if self.mode == (ViewMode::Text { wrap: false }) {
            let col = self.left_col as i64;
            self.left_col = col.saturating_add(n).clamp(0, MAX_LEFT_COL as i64) as usize;
        }
    }

    /// Position as a percentage: 100 once the last rendered screen reaches
    /// EOF (or the file is empty), otherwise the top offset's share of the file.
    pub fn position_percent(&self) -> u8 {
        let len = self.src.len();
        if len == 0
            || self
                .screen
                .is_some_and(|s| s.top == self.top && s.end >= len)
        {
            return 100;
        }
        (u128::from(self.top.line) * 100 / u128::from(len)).min(100) as u8
    }

    /// Renders up to `height` rows of `width` columns from the top. Returns no
    /// rows when either dimension is 0. Remembers both for scrolling.
    pub fn visible(&mut self, height: u16, width: u16) -> io::Result<Vec<ViewRow>> {
        self.last_height = height;
        if width > 0 {
            self.last_width = width;
        }
        self.screen = None;
        self.screen_lossy = false;
        if height == 0 || width == 0 {
            return Ok(Vec::new());
        }
        let (rows, end) = match self.mode {
            ViewMode::Hex => self.hex_rows(height)?,
            ViewMode::Text { wrap: false } => self.text_rows(height, width)?,
            ViewMode::Text { wrap: true } => self.wrapped_rows(height, width)?,
        };
        self.screen_lossy = rows.iter().any(|r| r.lossy);
        self.screen = Some(Screen {
            top: self.top,
            mode: self.mode,
            first: rows.first().map_or(self.top.line, |r| r.offset),
            end,
        });
        Ok(rows)
    }

    fn mark(&self) -> Option<Range<u64>> {
        self.current.map(|(off, len)| off..off + len as u64)
    }

    fn lines(&mut self) -> Lines<'_> {
        Lines {
            src: &mut self.src,
            fmt: self.fmt,
        }
    }

    /// Decodes the row starting at `start`; `col_limit` stops early once that
    /// many columns are filled. Returns the cells, lossiness and row bounds.
    fn row_cells(
        &mut self,
        start: u64,
        col_limit: Option<usize>,
    ) -> io::Result<(Vec<Cell>, bool, u64)> {
        let fmt = self.fmt;
        let bounds = self.lines().row_bounds(start)?;
        let mut bytes = self.src.read(start, bounds.content_end)?;
        if bounds.next > bounds.content_end {
            // Hide the CR of a CRLF line ending.
            let unit = fmt.unit() as usize;
            if bytes.len() >= unit && fmt.unit_at(&bytes, bytes.len() - unit) == Some(0x0D) {
                bytes.truncate(bytes.len() - unit);
            }
        }
        let mut cells = Vec::new();
        let lossy = render::decode_cells(fmt.enc, &bytes, start, col_limit, &mut cells);
        Ok((cells, lossy, bounds.next))
    }

    fn text_rows(&mut self, height: u16, width: u16) -> io::Result<(Vec<ViewRow>, u64)> {
        let mark = self.mark();
        let len = self.src.len();
        let mut rows = Vec::with_capacity(height as usize);
        let mut pos = self.top.line;
        let mut shown = Vec::with_capacity(height as usize);
        while rows.len() < height as usize && pos < len {
            let limit = self
                .left_col
                .saturating_add(width as usize)
                .saturating_add(1);
            let (cells, lossy, next) = self.row_cells(pos, Some(limit))?;
            let roles = self.row_roles(pos);
            let laid = render::window(
                &cells,
                self.left_col,
                width as usize,
                mark.as_ref(),
                roles.as_deref(),
            );
            rows.push(ViewRow {
                offset: pos,
                text: laid.text,
                lossy,
                highlight: laid.highlight,
                styles: laid.styles,
            });
            shown.push(pos);
            pos = next;
        }
        self.want_rows(&shown, height as usize);
        Ok((rows, pos))
    }

    fn wrapped_rows(&mut self, height: u16, width: u16) -> io::Result<(Vec<ViewRow>, u64)> {
        let mark = self.mark();
        let len = self.src.len();
        let mut rows = Vec::with_capacity(height as usize);
        let mut line = self.top.line;
        let mut skip = self.top.sub;
        let mut shown = Vec::new();
        while rows.len() < height as usize && line < len {
            let (cells, lossy, next) = self.row_cells(line, None)?;
            let roles = self.row_roles(line);
            shown.push(line);
            let points = render::wrap_points(&cells, width as usize);
            if skip >= points.len() {
                skip = points.len() - 1;
                self.top.sub = skip;
            }
            for (k, &p) in points.iter().enumerate().skip(skip) {
                if rows.len() == height as usize {
                    let resume = cells.get(p).map_or(next, |c| c.off);
                    self.want_rows(&shown, height as usize);
                    return Ok((rows, resume));
                }
                let end = points.get(k + 1).copied().unwrap_or(cells.len());
                let laid = render::wrapped_row(&cells[p..end], mark.as_ref(), roles.as_deref());
                rows.push(ViewRow {
                    offset: cells.get(p).map_or(line, |c| c.off),
                    text: laid.text,
                    lossy,
                    highlight: laid.highlight,
                    styles: laid.styles,
                });
            }
            skip = 0;
            line = next;
        }
        self.want_rows(&shown, height as usize);
        Ok((rows, line))
    }

    fn hex_rows(&mut self, height: u16) -> io::Result<(Vec<ViewRow>, u64)> {
        let mark = self.mark();
        let len = self.src.len();
        let digits = (64 - len.leading_zeros() as usize).div_ceil(4).max(10);
        let mut rows = Vec::with_capacity(height as usize);
        let mut pos = self.top.line;
        while rows.len() < height as usize && pos < len {
            let bytes = self.src.read(pos, pos + HEX_ROW)?;
            let laid = render::hex_row(pos, &bytes, digits, mark.as_ref());
            rows.push(ViewRow {
                offset: pos,
                text: laid.text,
                lossy: false,
                highlight: laid.highlight,
                styles: laid.styles,
            });
            pos += HEX_ROW;
        }
        Ok((rows, pos.min(len)))
    }
}
