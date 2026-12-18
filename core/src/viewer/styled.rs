//! Switching syntax highlighting of a [`FileViewer`] on and off.

use super::syntax::{Highlighter, LineRoles, SyntaxStats, SyntaxStatus};
use super::{FileViewer, ViewMode};
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Highlighting state of a viewer.
pub(super) enum Syntax {
    /// Switched off.
    Off,
    /// Switched on but not running, for this reason.
    Skipped(String),
    /// Running.
    On(Box<Highlighter>),
}

impl FileViewer {
    /// Switches syntax highlighting on or off. Files over `max_size` bytes
    /// stay plain. The grammar is chosen on a worker thread, by the file
    /// name and the first line; until rows come back from it they show
    /// plain, and [`poll_syntax`](Self::poll_syntax) reports when they do.
    pub fn set_syntax(&mut self, on: bool, max_size: u64) -> io::Result<()> {
        self.syntax_max = max_size;
        if !on {
            self.syntax = Syntax::Off;
            return Ok(());
        }
        if matches!(self.syntax, Syntax::On(_)) {
            return Ok(());
        }
        self.syntax = if self.src.len() > max_size {
            Syntax::Skipped("file too large".into())
        } else {
            Syntax::On(Box::new(Highlighter::start(
                &self.src,
                self.fmt,
                self.name.clone(),
            )?))
        };
        Ok(())
    }

    /// Toggles highlighting (with the size limit last given to
    /// [`set_syntax`](Self::set_syntax)).
    pub fn toggle_syntax(&mut self) -> io::Result<()> {
        let on = matches!(self.syntax, Syntax::Off);
        self.set_syntax(on, self.syntax_max)
    }

    /// Whether highlighting is on and what it found.
    pub fn syntax_status(&self) -> SyntaxStatus {
        match &self.syntax {
            Syntax::Off => SyntaxStatus::Off,
            Syntax::Skipped(why) => SyntaxStatus::Plain(why.clone()),
            Syntax::On(h) => h.status().clone(),
        }
    }

    /// Takes rows the worker has highlighted. Returns whether the screen
    /// should be redrawn. Cheap; call it on every tick.
    pub fn poll_syntax(&mut self) -> bool {
        match &mut self.syntax {
            Syntax::On(h) => h.poll(),
            _ => false,
        }
    }

    /// `(bytes parsed, parser states saved)` by the worker so far.
    pub fn syntax_stats(&self) -> Option<(u64, u64)> {
        match &self.syntax {
            Syntax::On(h) => {
                let s: &SyntaxStats = h.stats();
                Some((
                    s.bytes_parsed.load(Ordering::Relaxed),
                    s.checkpoints.load(Ordering::Relaxed),
                ))
            }
            _ => None,
        }
    }

    /// The cached roles of the row starting at `row`, in text mode.
    pub(super) fn row_roles(&self, row: u64) -> Option<Arc<LineRoles>> {
        match (&self.syntax, self.mode) {
            (Syntax::On(h), ViewMode::Text { .. }) => h.roles(row),
            _ => None,
        }
    }

    /// Asks the worker for the rows on screen and `extra` rows after them.
    pub(super) fn want_rows(&mut self, rows: &[u64], extra: usize) {
        if let Syntax::On(h) = &mut self.syntax {
            h.want(rows, extra);
        }
    }

    /// After a reload: the length changed, and the encoding may have.
    pub(super) fn syntax_reloaded(&mut self, new_len: u64, restart: bool) -> io::Result<()> {
        let on = !matches!(self.syntax, Syntax::Off);
        if restart || new_len > self.syntax_max {
            self.syntax = Syntax::Off;
            return self.set_syntax(on, self.syntax_max);
        }
        if let Syntax::On(h) = &mut self.syntax {
            h.set_len(new_len);
        } else if on {
            self.syntax = Syntax::Off;
            return self.set_syntax(true, self.syntax_max);
        }
        Ok(())
    }
}
