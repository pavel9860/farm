//! Literal search and replace for [`TextBuffer`].

use super::TextBuffer;

impl TextBuffer {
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
