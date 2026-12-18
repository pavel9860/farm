//! Navigation and reload for [`FileViewer`].

use super::render::{self, HEX_ROW};
use super::{FileViewer, Pos, SNIFF_LEN, ViewMode, detect};
use std::io;

impl FileViewer {
    fn wrap_width(&self) -> Option<usize> {
        match self.mode {
            ViewMode::Text { wrap: true } if self.last_width > 0 => {
                Some(usize::from(self.last_width))
            }
            _ => None,
        }
    }

    /// Lowest valid top offset in the current mode.
    fn first_line(&self) -> u64 {
        match self.mode {
            ViewMode::Hex => 0,
            ViewMode::Text { .. } => self.fmt.ds,
        }
    }

    /// Offsets where each wrapped screen row of the logical row `line` begins.
    fn sub_starts(&mut self, line: u64, width: usize) -> io::Result<Vec<u64>> {
        let (cells, _, _) = self.row_cells(line, None)?;
        Ok(render::wrap_points(&cells, width)
            .into_iter()
            .map(|p| cells.get(p).map_or(line, |c| c.off))
            .collect())
    }

    fn sub_count(&mut self, line: u64) -> io::Result<usize> {
        match self.wrap_width() {
            Some(w) => Ok(self.sub_starts(line, w)?.len()),
            None => Ok(1),
        }
    }

    fn next_pos(&mut self, p: Pos) -> io::Result<Option<Pos>> {
        let len = self.src.len();
        let next = match self.mode {
            ViewMode::Hex => p.line + HEX_ROW,
            ViewMode::Text { .. } => {
                if p.sub + 1 < self.sub_count(p.line)? {
                    return Ok(Some(Pos {
                        line: p.line,
                        sub: p.sub + 1,
                    }));
                }
                self.lines().row_bounds(p.line)?.next
            }
        };
        Ok((next < len).then_some(Pos { line: next, sub: 0 }))
    }

    fn prev_pos(&mut self, p: Pos) -> io::Result<Option<Pos>> {
        if p.sub > 0 {
            return Ok(Some(Pos {
                line: p.line,
                sub: p.sub - 1,
            }));
        }
        if p.line <= self.first_line() {
            return Ok(None);
        }
        match self.mode {
            ViewMode::Hex => Ok(Some(Pos {
                line: p.line.saturating_sub(HEX_ROW),
                sub: 0,
            })),
            ViewMode::Text { .. } => {
                let line = self.lines().start_at_or_before(p.line - 1)?;
                let sub = self.sub_count(line)? - 1;
                Ok(Some(Pos { line, sub }))
            }
        }
    }

    /// Top position that shows the last `height` screen rows.
    fn end_pos(&mut self, height: u16) -> io::Result<Pos> {
        let len = self.src.len();
        let mut p = match self.mode {
            ViewMode::Hex => Pos {
                line: len.saturating_sub(1) / HEX_ROW * HEX_ROW,
                sub: 0,
            },
            ViewMode::Text { .. } => {
                let line = self.lines().last_row_start()?;
                let sub = if line < len {
                    self.sub_count(line)? - 1
                } else {
                    0
                };
                Pos { line, sub }
            }
        };
        for _ in 1..height.max(1) {
            match self.prev_pos(p)? {
                Some(q) => p = q,
                None => break,
            }
        }
        Ok(p)
    }

    /// Moves `n` screen rows, stopping at the start and at the last page.
    fn scroll_rows(&mut self, n: i64, height: u16) -> io::Result<()> {
        if n > 0 {
            let max = self.end_pos(height)?;
            for _ in 0..n {
                if self.top >= max {
                    break;
                }
                match self.next_pos(self.top)? {
                    Some(p) => self.top = p,
                    None => break,
                }
            }
        } else {
            for _ in 0..n.unsigned_abs() {
                match self.prev_pos(self.top)? {
                    Some(p) => self.top = p,
                    None => break,
                }
            }
        }
        Ok(())
    }

    /// Scrolls `n` screen rows (negative: up), never past the last page for
    /// the height of the last `visible()` call.
    pub fn scroll_lines(&mut self, n: i64) -> io::Result<()> {
        self.scroll_rows(n, self.last_height)
    }

    /// Scrolls `n` pages of `height` rows (negative: up).
    pub fn page(&mut self, n: i64, height: u16) -> io::Result<()> {
        self.scroll_rows(n.saturating_mul(i64::from(height)), height)
    }

    /// Goes to the start of the file.
    pub fn home(&mut self) {
        self.top = Pos {
            line: self.first_line(),
            sub: 0,
        };
        self.left_col = 0;
    }

    /// Positions the top so the last `height` rows are visible, scanning
    /// backwards from EOF only.
    pub fn end(&mut self, height: u16) -> io::Result<()> {
        self.top = self.end_pos(height)?;
        Ok(())
    }

    /// Goes to the row containing `percent`% of the file (100 = [`end`](Self::end)
    /// for the last rendered height).
    pub fn goto_percent(&mut self, percent: u8) -> io::Result<()> {
        if percent >= 100 {
            return self.end(self.last_height);
        }
        let lo = self.first_line();
        let span = self.src.len().saturating_sub(lo);
        let target = lo + (u128::from(span) * u128::from(percent) / 100) as u64;
        self.goto_offset(target)
    }

    /// Goes to the row containing byte `offset` (clamped to the file).
    pub fn goto_offset(&mut self, offset: u64) -> io::Result<()> {
        self.top = self.pos_for_offset(offset)?;
        Ok(())
    }

    /// Screen position whose row contains `off`.
    pub(super) fn pos_for_offset(&mut self, off: u64) -> io::Result<Pos> {
        let len = self.src.len();
        let first = self.first_line();
        if len <= first {
            return Ok(Pos {
                line: first,
                sub: 0,
            });
        }
        let off = off.clamp(first, len - 1);
        match self.mode {
            ViewMode::Hex => Ok(Pos {
                line: off / HEX_ROW * HEX_ROW,
                sub: 0,
            }),
            ViewMode::Text { .. } => {
                let line = self.lines().start_at_or_before(off)?;
                let sub = match self.wrap_width() {
                    Some(w) => self
                        .sub_starts(line, w)?
                        .iter()
                        .rposition(|&s| s <= off)
                        .unwrap_or(0),
                    None => 0,
                };
                Ok(Pos { line, sub })
            }
        }
    }

    /// Offset of the first byte on the top screen row.
    pub(super) fn top_offset(&mut self) -> io::Result<u64> {
        match self.wrap_width() {
            Some(w) if self.top.sub > 0 => {
                let starts = self.sub_starts(self.top.line, w)?;
                Ok(starts.get(self.top.sub).copied().unwrap_or(self.top.line))
            }
            _ => Ok(self.top.line),
        }
    }

    /// Re-reads the file length from the open handle. Growth keeps the
    /// position (or, in follow mode at the last page, moves to the new last
    /// page); shrinking clamps the position into the file. Cached bytes are
    /// dropped either way, so in-place rewrites show up too.
    pub fn reload(&mut self) -> io::Result<()> {
        let old_len = self.src.len();
        let new_len = self.src.stat_len()?;
        let at_end = self.follow && {
            let end = self.end_pos(self.last_height)?;
            self.top >= end
        };
        self.src.set_len(new_len);
        let mut restart = false;
        if old_len < 3 && self.mode != ViewMode::Hex {
            let head = self.src.read(0, SNIFF_LEN)?;
            let (enc, ds) = detect(&head);
            restart = enc != self.fmt.enc || ds != self.fmt.ds;
            self.fmt.enc = enc;
            self.fmt.ds = ds;
        }
        if old_len != new_len || restart {
            self.syntax_reloaded(new_len, restart)?;
        }
        if self
            .current
            .is_some_and(|(off, len)| off + len as u64 > new_len)
        {
            self.current = None;
        }
        self.screen = None;
        if at_end || self.top.line >= new_len.max(self.first_line() + 1) {
            return self.end(self.last_height);
        }
        let sub = self.top.sub;
        self.top = self.pos_for_offset(self.top.line)?;
        self.top.sub = sub.min(self.sub_count(self.top.line)?.saturating_sub(1));
        Ok(())
    }

    /// Turns follow (tail) mode on or off. Turning it on jumps to the last
    /// page; afterwards, a [`reload`](Self::reload) that finds the file grown
    /// while the last page is shown moves to the new last page.
    pub fn set_follow(&mut self, on: bool) -> io::Result<()> {
        self.follow = on;
        if on {
            self.end(self.last_height)?;
        }
        Ok(())
    }
}
