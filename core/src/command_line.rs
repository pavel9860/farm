//! The command-line input buffer and its history.
//!
//! The cursor is a byte offset that is always kept on a UTF-8 character
//! boundary, so editing never splits a multi-byte character.

use std::collections::VecDeque;

/// An editable single-line buffer with a cursor.
#[derive(Debug, Clone, Default)]
pub struct CommandLine {
    buffer: String,
    cursor: usize,
}

impl CommandLine {
    /// An empty line.
    pub fn new() -> Self {
        Self::default()
    }

    /// The current text.
    pub fn text(&self) -> &str {
        &self.buffer
    }

    /// Cursor position as a byte offset into [`text`](Self::text).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Whether the line is empty.
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Inserts `c` at the cursor and moves past it.
    pub fn insert_char(&mut self, c: char) {
        self.buffer.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    /// Inserts `s` at the cursor and moves past it.
    pub fn insert_str(&mut self, s: &str) {
        self.buffer.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    /// Replaces the whole line and puts the cursor at the end.
    pub fn set_text(&mut self, text: &str) {
        self.buffer.clear();
        self.buffer.push_str(text);
        self.cursor = self.buffer.len();
    }

    /// Empties the line.
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
    }

    /// Deletes the character before the cursor.
    pub fn backspace(&mut self) {
        if let Some(prev) = self.prev_boundary() {
            self.buffer.drain(prev..self.cursor);
            self.cursor = prev;
        }
    }

    /// Deletes the character under the cursor.
    pub fn delete_forward(&mut self) {
        if let Some(next) = self.next_boundary() {
            self.buffer.drain(self.cursor..next);
        }
    }

    /// Deletes back to the start of the previous word: first any
    /// whitespace before the cursor, then the non-whitespace run before
    /// that (Ctrl+W).
    pub fn delete_word_back(&mut self) {
        let before = &self.buffer[..self.cursor];
        let trimmed = before.trim_end();
        let start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8());
        self.buffer.drain(start..self.cursor);
        self.cursor = start;
    }

    /// Moves the cursor one character left.
    pub fn move_left(&mut self) {
        if let Some(prev) = self.prev_boundary() {
            self.cursor = prev;
        }
    }

    /// Moves the cursor one character right.
    pub fn move_right(&mut self) {
        if let Some(next) = self.next_boundary() {
            self.cursor = next;
        }
    }

    /// Moves the cursor to the start of the line.
    pub fn home(&mut self) {
        self.cursor = 0;
    }

    /// Moves the cursor to the end of the line.
    pub fn end(&mut self) {
        self.cursor = self.buffer.len();
    }

    /// Empties the line and returns what it held (Enter).
    pub fn submit(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.buffer)
    }

    fn prev_boundary(&self) -> Option<usize> {
        self.buffer[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
    }

    fn next_boundary(&self) -> Option<usize> {
        self.buffer[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8())
    }
}

/// Bounded command history with shell-style Up/Down navigation.
///
/// Navigation starts below the newest entry; the line being edited when
/// navigation began is kept and returned when moving back down past the
/// newest entry.
#[derive(Debug, Clone)]
pub struct History {
    entries: VecDeque<String>,
    capacity: usize,
    /// Index of the entry being shown, `None` when not navigating.
    position: Option<usize>,
    draft: String,
}

impl Default for History {
    fn default() -> Self {
        Self::new(1000)
    }
}

impl History {
    /// An empty history keeping at most `capacity` entries.
    pub fn new(capacity: usize) -> Self {
        History {
            entries: VecDeque::new(),
            capacity,
            position: None,
            draft: String::new(),
        }
    }

    /// Records a submitted line and ends navigation. Blank lines and an
    /// exact repeat of the newest entry are not recorded; the oldest entry
    /// is dropped when full.
    pub fn push(&mut self, line: &str) {
        self.reset_navigation();
        if line.trim().is_empty() || self.capacity == 0 {
            return;
        }
        if self.entries.back().is_some_and(|last| last == line) {
            return;
        }
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(line.to_owned());
    }

    /// Steps to the next older entry and returns it. `current` is the
    /// line being edited; it is remembered when navigation starts. At the
    /// oldest entry this keeps returning it. Returns `None` when empty.
    pub fn older(&mut self, current: &str) -> Option<&str> {
        let newest = self.entries.len().checked_sub(1)?;
        let pos = match self.position {
            None => {
                self.draft = current.to_owned();
                newest
            }
            Some(pos) => pos.saturating_sub(1),
        };
        self.position = Some(pos);
        self.entries.get(pos).map(String::as_str)
    }

    /// Steps to the next newer entry and returns it; past the newest entry
    /// returns the remembered in-progress line and ends navigation.
    /// Returns `None` when not navigating.
    pub fn newer(&mut self) -> Option<&str> {
        let pos = self.position?;
        if pos + 1 < self.entries.len() {
            self.position = Some(pos + 1);
            return self.entries.get(pos + 1).map(String::as_str);
        }
        self.position = None;
        Some(&self.draft)
    }

    /// Ends navigation without changing the history.
    pub fn reset_navigation(&mut self) {
        self.position = None;
        self.draft.clear();
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the history is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries from oldest to newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }
}
