//! A small in-memory text buffer for the built-in editor (F4): lines,
//! a cursor, undo/redo, literal search and an atomic save. Positions are
//! `(row, column)` with the column counted in characters.

use std::fs;
use std::io;
use std::path::Path;

/// Files larger than this are not opened in the built-in editor (the whole
/// text is held in memory).
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

pub use crate::textenc::Encoding;

/// A position: line, then character column.
pub type Pos = (usize, usize);

#[derive(Debug, Clone)]
struct Edit {
    at: Pos,
    removed: String,
    inserted: String,
    cursor_before: Pos,
}

/// The text being edited.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    lines: Vec<String>,
    cursor: Pos,
    /// Column the cursor tries to return to when moving vertically.
    want: usize,
    crlf: bool,
    final_newline: bool,
    encoding: Encoding,
    bom: bool,
    indent_tabs: bool,
    /// Selection start; the other end is the cursor.
    anchor: Option<Pos>,
    /// First row changed since the last [`TextBuffer::take_dirty_from`].
    dirty_from: Option<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// Undo depth at the last save; `None` when that state is unreachable.
    saved_at: Option<usize>,
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn byte_of(s: &str, col: usize) -> usize {
    s.char_indices().nth(col).map_or(s.len(), |(i, _)| i)
}

impl TextBuffer {
    /// An empty buffer.
    pub fn new() -> TextBuffer {
        TextBuffer::from_text("")
    }

    /// A buffer holding `text` (`\n` or `\r\n` line ends).
    pub fn from_text(text: &str) -> TextBuffer {
        let crlf = text.contains("\r\n");
        let final_newline = text.ends_with('\n');
        let body = text.strip_suffix('\n').unwrap_or(text);
        let mut lines: Vec<String> = body
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let tabs = lines.iter().filter(|l| l.starts_with('\t')).count();
        let spaces = lines.iter().filter(|l| l.starts_with("  ")).count();
        TextBuffer {
            lines,
            cursor: (0, 0),
            want: 0,
            crlf,
            final_newline,
            encoding: Encoding::Utf8,
            bom: false,
            indent_tabs: tabs > spaces,
            anchor: None,
            dirty_from: None,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
        }
    }

    /// Reads `path`. Valid UTF-8 opens as such; anything else (other
    /// encodings, binary data) opens byte-for-byte as Latin-1 so it saves
    /// back unchanged. Fails with `InvalidInput` past [`MAX_BYTES`].
    pub fn open(path: &Path) -> io::Result<TextBuffer> {
        if fs::metadata(path)?.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("file is larger than {} MiB", MAX_BYTES >> 20),
            ));
        }
        TextBuffer::from_bytes(fs::read(path)?)
    }

    /// Decodes `bytes` as [`TextBuffer::open`] does.
    pub fn from_bytes(bytes: Vec<u8>) -> io::Result<TextBuffer> {
        TextBuffer::decode_bytes(&bytes, None)
    }

    fn decode_bytes(bytes: &[u8], forced: Option<Encoding>) -> io::Result<TextBuffer> {
        let d = crate::textenc::decode(bytes, forced)?;
        let mut b = TextBuffer::from_text(&d.text);
        b.encoding = d.encoding;
        b.bom = d.bom;
        Ok(b)
    }

    /// Reads `path` as `encoding` instead of detecting it.
    pub fn open_as(path: &Path, encoding: Encoding) -> io::Result<TextBuffer> {
        if fs::metadata(path)?.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file is too large",
            ));
        }
        TextBuffer::decode_bytes(&fs::read(path)?, Some(encoding))
    }

    /// Whether the file indents with tabs (so Tab should insert one).
    pub fn uses_tabs(&self) -> bool {
        self.indent_tabs
    }

    /// Removes spaces and tabs at the ends of lines, as one undoable step.
    /// Returns how many lines changed.
    pub fn trim_trailing_whitespace(&mut self) -> usize {
        let trimmed: Vec<&str> = self
            .lines
            .iter()
            .map(|l| l.trim_end_matches([' ', '\t']))
            .collect();
        let changed = trimmed
            .iter()
            .zip(&self.lines)
            .filter(|(t, l)| t.len() != l.len())
            .count();
        if changed > 0 {
            let before = self.cursor;
            let text = trimmed.join("\n");
            let last = self.lines.len() - 1;
            self.do_edit((0, 0), (last, self.line_len(last)), &text);
            self.cursor = self.clamp(before);
            self.want = self.cursor.1;
        }
        changed
    }

    /// The file's encoding.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The whole text with the file's original line ends.
    pub fn to_text(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut out = self.lines.join(eol);
        if self.final_newline {
            out.push_str(eol);
        }
        out
    }

    /// Writes the text to `path` atomically, keeping the file's
    /// permissions, and marks the buffer saved.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let perms = fs::metadata(&target).map(|m| m.permissions()).ok();
        let bytes = self.to_bytes()?;
        crate::state::write_atomic(&target, &bytes)?;
        if let Some(p) = perms {
            let _ = fs::set_permissions(&target, p);
        }
        self.saved_at = Some(self.undo.len());
        Ok(())
    }

    /// The bytes [`TextBuffer::save`] writes. Fails when a character does
    /// not fit the file's encoding.
    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        crate::textenc::encode(&self.to_text(), self.encoding, self.bom)
    }

    /// Lines of text.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// The cursor.
    pub fn cursor(&self) -> Pos {
        self.cursor
    }

    /// Whether there are unsaved changes.
    pub fn is_modified(&self) -> bool {
        self.saved_at != Some(self.undo.len())
    }

    fn line_len(&self, row: usize) -> usize {
        char_len(&self.lines[row])
    }

    fn clamp(&self, (row, col): Pos) -> Pos {
        let row = row.min(self.lines.len() - 1);
        (row, col.min(self.line_len(row)))
    }

    /// Text between two positions (ordered).
    fn text_in(&self, from: Pos, to: Pos) -> String {
        if from.0 == to.0 {
            let l = &self.lines[from.0];
            return l[byte_of(l, from.1)..byte_of(l, to.1)].to_owned();
        }
        let first = &self.lines[from.0];
        let mut out = first[byte_of(first, from.1)..].to_owned();
        for line in &self.lines[from.0 + 1..to.0] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[to.0];
        out.push_str(&last[..byte_of(last, to.1)]);
        out
    }

    /// Where the cursor ends up after `text` is inserted at `at`.
    fn end_of(at: Pos, text: &str) -> Pos {
        let n = text.matches('\n').count();
        if n == 0 {
            (at.0, at.1 + char_len(text))
        } else {
            (at.0 + n, char_len(text.rsplit('\n').next().unwrap_or("")))
        }
    }

    /// Replaces `from..to` with `text`; the one primitive all edits use.
    fn splice(&mut self, from: Pos, to: Pos, text: &str) {
        let head = {
            let l = &self.lines[from.0];
            l[..byte_of(l, from.1)].to_owned()
        };
        let tail = {
            let l = &self.lines[to.0];
            l[byte_of(l, to.1)..].to_owned()
        };
        let joined = format!("{head}{text}{tail}");
        let new: Vec<String> = joined.split('\n').map(str::to_owned).collect();
        self.lines.splice(from.0..=to.0, new);
    }

    fn do_edit(&mut self, from: Pos, to: Pos, text: &str) {
        let removed = self.text_in(from, to);
        if removed.is_empty() && text.is_empty() {
            return;
        }
        let cursor_before = self.cursor;
        self.touch(from.0);
        self.splice(from, to, text);
        self.cursor = TextBuffer::end_of(from, text);
        self.want = self.cursor.1;
        self.redo.clear();
        // Keep "saved" reachable only while the undo stack is not cut.
        if self.saved_at.is_some_and(|d| d > self.undo.len()) {
            self.saved_at = None;
        }
        let mergeable = removed.is_empty()
            && char_len(text) == 1
            && text != "\n"
            && self.saved_at != Some(self.undo.len())
            && self.undo.last().is_some_and(|last| {
                last.removed.is_empty()
                    && !last.inserted.contains('\n')
                    && TextBuffer::end_of(last.at, &last.inserted) == from
            });
        if mergeable {
            if let Some(last) = self.undo.last_mut() {
                last.inserted.push_str(text);
            }
            return;
        }
        self.undo.push(Edit {
            at: from,
            removed,
            inserted: text.to_owned(),
            cursor_before,
        });
    }

    fn touch(&mut self, row: usize) {
        self.anchor = None;
        self.dirty_from = Some(self.dirty_from.map_or(row, |d| d.min(row)));
    }

    /// The first row changed since the last call, if any (for caches of
    /// per-row data such as highlighting).
    pub fn take_dirty_from(&mut self) -> Option<usize> {
        self.dirty_from.take()
    }

    /// The selected range, ordered, if any.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor.filter(|a| *a != self.cursor)?;
        Some(if a <= self.cursor {
            (a, self.cursor)
        } else {
            (self.cursor, a)
        })
    }

    /// The selected text.
    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.text_in(a, b))
    }

    /// Call before a cursor move: with `extend` the selection grows to the
    /// new cursor, without it the selection is dropped.
    pub fn set_selecting(&mut self, extend: bool) {
        if !extend {
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
    }

    /// Selects everything.
    pub fn select_all(&mut self) {
        self.anchor = Some((0, 0));
        self.bottom_keep_anchor();
    }

    fn bottom_keep_anchor(&mut self) {
        let row = self.lines.len() - 1;
        self.cursor = (row, self.line_len(row));
        self.want = self.cursor.1;
    }

    /// Deletes the selection. Returns whether there was one.
    pub fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((a, b)) => {
                self.do_edit(a, b, "");
                true
            }
            None => {
                self.anchor = None;
                false
            }
        }
    }

    /// Removes the selection and returns its text (cut).
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        self.delete_selection();
        Some(text)
    }

    /// Types a character at the cursor.
    pub fn insert_char(&mut self, c: char) {
        let (at, to) = self.insert_range();
        let mut buf = [0; 4];
        self.do_edit(at, to, c.encode_utf8(&mut buf));
    }

    /// Inserts text (possibly several lines) at the cursor.
    pub fn insert_str(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let (at, to) = self.insert_range();
        self.do_edit(at, to, &text);
    }

    /// What typing replaces: the selection, or nothing at the cursor.
    fn insert_range(&self) -> (Pos, Pos) {
        self.selection().unwrap_or((self.cursor, self.cursor))
    }

    /// Splits the line at the cursor, copying its indentation.
    pub fn insert_newline(&mut self) {
        let line = &self.lines[self.cursor.0];
        let indent: String = line
            .chars()
            .take(self.cursor.1)
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let (at, to) = self.insert_range();
        self.do_edit(at, to, &format!("\n{indent}"));
    }

    /// Deletes the character before the cursor (joins lines at column 0).
    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let (row, col) = self.cursor;
        let from = if col > 0 {
            (row, col - 1)
        } else if row > 0 {
            (row - 1, self.line_len(row - 1))
        } else {
            return;
        };
        self.do_edit(from, self.cursor, "");
    }

    /// Deletes the character under the cursor (joins lines at the end).
    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let (row, col) = self.cursor;
        let to = if col < self.line_len(row) {
            (row, col + 1)
        } else if row + 1 < self.lines.len() {
            (row + 1, 0)
        } else {
            return;
        };
        let at = self.cursor;
        self.do_edit(at, to, "");
        self.cursor = at;
    }

    /// Deletes the whole current line.
    pub fn delete_line(&mut self) {
        let row = self.cursor.0;
        let (from, to) = if row + 1 < self.lines.len() {
            ((row, 0), (row + 1, 0))
        } else if row > 0 {
            ((row - 1, self.line_len(row - 1)), (row, self.line_len(row)))
        } else {
            ((0, 0), (0, self.line_len(0)))
        };
        self.do_edit(from, to, "");
        self.cursor = self.clamp((row, 0));
    }

    /// Undoes the last edit. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        let end = TextBuffer::end_of(e.at, &e.inserted);
        self.touch(e.at.0);
        self.splice(e.at, end, &e.removed);
        self.cursor = self.clamp(e.cursor_before);
        self.want = self.cursor.1;
        self.redo.push(e);
        true
    }

    /// Redoes the last undone edit. Returns whether there was one.
    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        let end = TextBuffer::end_of(e.at, &e.removed);
        self.touch(e.at.0);
        self.splice(e.at, end, &e.inserted);
        self.cursor = TextBuffer::end_of(e.at, &e.inserted);
        self.want = self.cursor.1;
        self.undo.push(e);
        true
    }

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

    /// Selects the next occurrence of `needle` after the cursor (cursor at
    /// its end), wrapping once. Returns whether one was found.
    pub fn find_next(&mut self, needle: &str, case_sensitive: bool) -> bool {
        if needle.is_empty() {
            return false;
        }
        let fold = |s: &str| -> Vec<char> {
            s.chars()
                .map(|c| {
                    if case_sensitive {
                        c
                    } else {
                        c.to_lowercase().next().unwrap_or(c)
                    }
                })
                .collect()
        };
        let needle = fold(needle);
        let n = self.lines.len();
        // Search from the end of the selection, so repeating moves on.
        let from = self.selection().map_or(self.cursor, |(_, b)| b);
        for step in 0..=n {
            let row = (from.0 + step) % n;
            let chars = fold(&self.lines[row]);
            let start = if step == 0 { from.1 } else { 0 };
            let stop = if step == n { from.1 } else { usize::MAX };
            let found = (start..=chars.len())
                .take_while(|i| *i < stop || *i == start)
                .find(|&i| chars[i..].starts_with(&needle));
            if let Some(i) = found {
                self.anchor = Some((row, i));
                self.cursor = (row, i + needle.len());
                self.want = self.cursor.1;
                return true;
            }
        }
        false
    }

    /// Replaces the selection if it is a match for `needle`, then moves to
    /// the next match. Returns whether a replacement was made.
    pub fn replace_current(&mut self, needle: &str, with: &str, case_sensitive: bool) -> bool {
        let same = |a: &str, b: &str| {
            if case_sensitive {
                a == b
            } else {
                a.to_lowercase() == b.to_lowercase()
            }
        };
        let replaced = match self.selection() {
            Some((a, b)) if same(&self.text_in(a, b), needle) => {
                self.do_edit(a, b, &with.replace("\r\n", "\n"));
                true
            }
            _ => false,
        };
        self.find_next(needle, case_sensitive);
        replaced
    }

    /// Replaces every match in the text as one undoable step. Returns how
    /// many were replaced.
    pub fn replace_all(&mut self, needle: &str, with: &str, case_sensitive: bool) -> usize {
        if needle.is_empty() {
            return 0;
        }
        let before = self.cursor;
        let text = self.lines.join("\n");
        let with = with.replace("\r\n", "\n");
        let (new, count) = replace_matches(&text, needle, &with, case_sensitive);
        if count > 0 {
            let end = (self.lines.len() - 1, self.line_len(self.lines.len() - 1));
            self.do_edit((0, 0), end, &new);
            self.cursor = self.clamp(before);
            self.want = self.cursor.1;
        }
        count
    }
}

fn replace_matches(text: &str, needle: &str, with: &str, case_sensitive: bool) -> (String, usize) {
    let fold = |c: char| {
        if case_sensitive {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let hay: Vec<char> = text.chars().collect();
    let key: Vec<char> = needle.chars().map(fold).collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut count) = (0, 0);
    while i < hay.len() {
        if i + key.len() <= hay.len()
            && hay[i..i + key.len()]
                .iter()
                .map(|&c| fold(c))
                .eq(key.iter().copied())
        {
            out.push_str(with);
            i += key.len();
            count += 1;
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    (out, count)
}

impl Default for TextBuffer {
    fn default() -> Self {
        TextBuffer::new()
    }
}
