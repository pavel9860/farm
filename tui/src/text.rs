//! Display-width aware string helpers.
//!
//! Widths are measured per extended grapheme cluster with `unicode-width`,
//! the same way ratatui's buffer measures them, so a string fitted here
//! never overflows the cells it is drawn into. Strings are only ever cut at
//! grapheme boundaries.

use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Marker appended or prepended when text is cut.
pub const ELLIPSIS: &str = "…";

/// Display width of one grapheme cluster. Control characters count as zero,
/// matching ratatui, which drops them.
fn grapheme_width(g: &str) -> usize {
    if g.contains(char::is_control) {
        0
    } else {
        g.width()
    }
}

/// Display width of `s` in terminal cells.
pub fn width(s: &str) -> usize {
    s.graphemes(true).map(grapheme_width).sum()
}

/// `s` with every control character replaced by `?`, so names containing
/// newlines or escape bytes cannot corrupt the screen.
pub fn sanitize(s: &str) -> Cow<'_, str> {
    if s.contains(char::is_control) {
        Cow::Owned(
            s.chars()
                .map(|c| if c.is_control() { '?' } else { c })
                .collect(),
        )
    } else {
        Cow::Borrowed(s)
    }
}

/// The longest prefix of `s` that fits in `max` cells.
fn take_prefix(s: &str, max: usize) -> (&str, usize) {
    let mut used = 0;
    let mut end = 0;
    for (idx, g) in s.grapheme_indices(true) {
        let w = grapheme_width(g);
        if used + w > max {
            break;
        }
        used += w;
        end = idx + g.len();
    }
    (&s[..end], used)
}

/// The longest suffix of `s` that fits in `max` cells.
fn take_suffix(s: &str, max: usize) -> (&str, usize) {
    let mut used = 0;
    let mut start = s.len();
    for (idx, g) in s.grapheme_indices(true).rev() {
        let w = grapheme_width(g);
        if used + w > max {
            break;
        }
        used += w;
        start = idx;
    }
    (&s[start..], used)
}

/// The longest prefix of `s` that fits in `max` cells, cut without a
/// marker.
pub fn cut(s: &str, max: usize) -> &str {
    take_prefix(s, max).0
}

/// `s` cut to at most `max` cells, ending in `…` when anything was cut.
pub fn truncate_end(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let (head, _) = take_prefix(s, max - 1);
    format!("{head}{ELLIPSIS}")
}

/// `s` cut to at most `max` cells from the left, starting with `…` when
/// anything was cut. Used for paths, whose tail matters most.
pub fn truncate_start(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let (tail, _) = take_suffix(s, max - 1);
    format!("{ELLIPSIS}{tail}")
}

/// `s` truncated with [`truncate_end`] and padded with spaces to exactly
/// `w` cells.
pub fn pad_right(s: &str, w: usize) -> String {
    let mut out = truncate_end(s, w);
    let used = width(&out);
    out.extend(std::iter::repeat_n(' ', w.saturating_sub(used)));
    out
}

/// `s` truncated with [`truncate_end`] and right-aligned in exactly `w`
/// cells.
pub fn pad_left(s: &str, w: usize) -> String {
    let cut = truncate_end(s, w);
    let used = width(&cut);
    let mut out = " ".repeat(w.saturating_sub(used));
    out.push_str(&cut);
    out
}

/// `s` centred in exactly `w` cells (truncated if wider).
pub fn center(s: &str, w: usize) -> String {
    let cut = truncate_end(s, w);
    let free = w.saturating_sub(width(&cut));
    let left = free / 2;
    format!("{}{}{}", " ".repeat(left), cut, " ".repeat(free - left))
}

/// The part of a single-line input to show in a field `w` cells wide so
/// that the cursor (a byte offset on a char boundary of `text`) stays
/// visible, and the cursor's column within that part.
pub fn input_window(text: &str, cursor: usize, w: usize) -> (String, usize) {
    if w == 0 {
        return (String::new(), 0);
    }
    let before = text.get(..cursor).unwrap_or(text);
    let before_w = width(before);
    if before_w < w {
        let (shown, _) = take_prefix(text, w);
        return (shown.to_owned(), before_w);
    }
    // Keep the last cell free for the cursor itself.
    let (tail, tail_w) = take_suffix(before, w - 1);
    let rest = text.get(cursor..).unwrap_or("");
    let (after, _) = take_prefix(rest, w - tail_w);
    (format!("{tail}{after}"), tail_w)
}

/// Splits `s` into lines of at most `w` cells, breaking at spaces where
/// possible and inside words only when a word alone is too wide.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_w = 0;
    for word in s.split_whitespace() {
        let word_w = width(word);
        let sep = usize::from(!line.is_empty());
        if line_w + sep + word_w <= w {
            if sep == 1 {
                line.push(' ');
            }
            line.push_str(word);
            line_w += sep + word_w;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let mut rest = word;
        while width(rest) > w {
            let (head, _) = take_prefix(rest, w);
            if head.is_empty() {
                break;
            }
            lines.push(head.to_owned());
            rest = &rest[head.len()..];
        }
        line.push_str(rest);
        line_w = width(rest);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_wide_characters_twice() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("日本"), 4);
        assert_eq!(width("a\u{301}"), 1);
    }

    #[test]
    fn truncation_never_splits_a_wide_character() {
        assert_eq!(truncate_end("日本語", 4), "日…");
        assert_eq!(width(&truncate_end("日本語", 4)), 3);
        assert_eq!(truncate_start("/home/日本語", 5), "…本語");
        assert_eq!(truncate_end("abc", 0), "");
        assert_eq!(truncate_end("abc", 3), "abc");
    }

    #[test]
    fn padding_fills_exactly() {
        assert_eq!(width(&pad_right("日本語", 5)), 5);
        assert_eq!(pad_left("12", 4), "  12");
        assert_eq!(center("ab", 6), "  ab  ");
    }

    #[test]
    fn sanitize_replaces_controls() {
        assert_eq!(sanitize("a\nb\x1b"), "a?b?");
        assert!(matches!(sanitize("plain"), Cow::Borrowed(_)));
    }

    #[test]
    fn wrap_breaks_at_spaces_and_splits_long_words() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
        assert_eq!(wrap("abcdefg", 3), vec!["abc", "def", "g"]);
        assert_eq!(wrap("", 3), vec![""]);
        assert_eq!(wrap("日本語", 4), vec!["日本", "語"]);
    }

    #[test]
    fn input_window_keeps_cursor_visible() {
        assert_eq!(input_window("hello", 5, 10), ("hello".to_owned(), 5));
        let (shown, col) = input_window("abcdefghij", 10, 5);
        assert_eq!(shown, "ghij");
        assert_eq!(col, 4);
        let (shown, col) = input_window("abcdefghij", 2, 5);
        assert_eq!(shown, "abcde");
        assert_eq!(col, 2);
    }
}
