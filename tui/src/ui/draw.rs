//! Low-level drawing helpers on a ratatui buffer. Every helper clips to
//! the rectangle it is given, so callers never need to check sizes.

use crate::style::Styles;
use crate::text;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Blanks `rect` and paints it with `style`.
pub fn fill(buf: &mut Buffer, rect: Rect, style: Style) {
    let rect = rect.intersection(buf.area);
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                cell.reset();
                cell.set_style(style);
            }
        }
    }
}

/// Writes `s` at `(x, y)`, at most `max` cells wide and never past the
/// buffer. Returns the column after the text.
pub fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, max: u16, style: Style) -> u16 {
    if !buf.area.contains(Position::new(x, y)) || max == 0 {
        return x;
    }
    let shown = text::sanitize(s);
    buf.set_stringn(x, y, shown, usize::from(max), style).0
}

/// Writes a styled line at `(x, y)` clipped to `max` cells.
pub fn put_line(buf: &mut Buffer, x: u16, y: u16, line: &Line<'_>, max: u16) {
    if buf.area.contains(Position::new(x, y)) && max > 0 {
        buf.set_line(x, y, line, max);
    }
}

/// Draws a double-line frame around `rect` with `title` centred in the
/// top edge (truncated from the left to fit).
pub fn frame(buf: &mut Buffer, rect: Rect, title: &str, border: Style, title_style: Style) {
    if rect.width < 2 || rect.height < 2 {
        fill(buf, rect, border);
        return;
    }
    let (l, r, t, b) = (rect.left(), rect.right() - 1, rect.top(), rect.bottom() - 1);
    let horizontal = "═".repeat(usize::from(rect.width - 2));
    put(buf, l + 1, t, &horizontal, rect.width - 2, border);
    put(buf, l + 1, b, &horizontal, rect.width - 2, border);
    for y in t + 1..b {
        put(buf, l, y, "║", 1, border);
        put(buf, r, y, "║", 1, border);
    }
    put(buf, l, t, "╔", 1, border);
    put(buf, r, t, "╗", 1, border);
    put(buf, l, b, "╚", 1, border);
    put(buf, r, b, "╝", 1, border);
    if !title.is_empty() && rect.width > 4 {
        let shown = format!(
            " {} ",
            text::truncate_start(title, usize::from(rect.width - 4))
        );
        let w = text::width(&shown) as u16;
        let x = l + (rect.width - w) / 2;
        put(buf, x, t, &shown, w, title_style);
    }
}

/// A horizontal separator joining a double frame: `╟────╢`.
pub fn separator(buf: &mut Buffer, rect: Rect, style: Style) {
    if rect.width < 2 {
        return;
    }
    let line = format!("╟{}╢", "─".repeat(usize::from(rect.width - 2)));
    put(buf, rect.x, rect.y, &line, rect.width, style);
}

/// A label with its `hotkey` letter underlined.
pub fn hotkey_spans(label: &str, hotkey: char, style: Style) -> Vec<Span<'static>> {
    let at = label
        .char_indices()
        .find(|(_, c)| c.to_ascii_lowercase() == hotkey);
    match at {
        Some((i, c)) => {
            let end = i + c.len_utf8();
            vec![
                Span::styled(label[..i].to_owned(), style),
                Span::styled(
                    label[i..end].to_owned(),
                    style.add_modifier(Modifier::UNDERLINED),
                ),
                Span::styled(label[end..].to_owned(), style),
            ]
        }
        None => vec![Span::styled(label.to_owned(), style)],
    }
}

/// Lays out `[ Label ]` buttons over as many lines of `width` cells as
/// needed. Returns the lines and the index of the line holding the
/// focused button.
pub fn button_rows(
    buttons: &[(&str, Option<char>)],
    focus: usize,
    width: u16,
    styles: &Styles,
) -> (Vec<Line<'static>>, usize) {
    let width = usize::from(width.max(1));
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut used = 0;
    let mut focus_row = 0;
    for (i, (label, hotkey)) in buttons.iter().enumerate() {
        let style = if i == focus {
            styles.focus()
        } else {
            styles.dialog()
        };
        let w = text::width(label) + 4;
        if used > 0 && used + 1 + w > width {
            rows.push(Vec::new());
            used = 0;
        }
        let row = rows.len() - 1;
        if let Some(spans) = rows.last_mut() {
            if used > 0 {
                spans.push(Span::styled(" ", styles.dialog()));
                used += 1;
            }
            spans.push(Span::styled("[ ", style));
            match hotkey {
                Some(h) => spans.extend(hotkey_spans(label, *h, style)),
                None => spans.push(Span::styled((*label).to_owned(), style)),
            }
            spans.push(Span::styled(" ]", style));
        }
        used += w;
        if i == focus {
            focus_row = row;
        }
    }
    let lines = rows.into_iter().map(Line::from).collect();
    (lines, focus_row)
}

/// Shows `lines` inside `rect`, scrolled so that line `focus` is visible.
/// Returns the screen row of each line shown, by line index.
pub fn lines_in(
    buf: &mut Buffer,
    rect: Rect,
    lines: &[Line<'_>],
    focus: usize,
) -> Vec<Option<u16>> {
    let height = usize::from(rect.height);
    let start = if lines.len() <= height {
        0
    } else {
        (focus + 1).saturating_sub(height).min(lines.len() - height)
    };
    let mut rows = vec![None; lines.len()];
    for (k, line) in lines.iter().enumerate().skip(start).take(height) {
        let y = rect.y + (k - start) as u16;
        put_line(buf, rect.x, y, line, rect.width);
        rows[k] = Some(y);
    }
    rows
}
