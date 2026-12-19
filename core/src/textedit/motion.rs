//! Cursor movement.

use super::*;

impl TextBuffer {
    /// Moves the cursor one character left, wrapping to the previous line.
    pub fn left(&mut self) {
        let (row, col) = self.cursor;
        self.cursor = if col > 0 {
            (row, col - 1)
        } else if row > 0 {
            (row - 1, self.line_len(row - 1))
        } else {
            (0, 0)
        };
        self.want = self.cursor.1;
    }

    /// Moves the cursor one character right, wrapping to the next line.
    pub fn right(&mut self) {
        let (row, col) = self.cursor;
        self.cursor = if col < self.line_len(row) {
            (row, col + 1)
        } else if row + 1 < self.lines.len() {
            (row + 1, 0)
        } else {
            (row, col)
        };
        self.want = self.cursor.1;
    }

    /// Moves up or down by `rows` lines, keeping the wanted column.
    pub fn move_rows(&mut self, rows: isize) {
        let row = self
            .cursor
            .0
            .saturating_add_signed(rows)
            .min(self.lines.len() - 1);
        self.cursor = (row, self.want.min(self.line_len(row)));
    }

    /// Start of the line.
    pub fn home(&mut self) {
        self.cursor.1 = 0;
        self.want = 0;
    }

    /// End of the line.
    pub fn end(&mut self) {
        self.cursor.1 = self.line_len(self.cursor.0);
        self.want = self.cursor.1;
    }

    /// Start of the text.
    pub fn top(&mut self) {
        self.cursor = (0, 0);
        self.want = 0;
    }

    /// End of the text.
    pub fn bottom(&mut self) {
        let row = self.lines.len() - 1;
        self.cursor = (row, self.line_len(row));
        self.want = self.cursor.1;
    }
}
