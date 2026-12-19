//! Rendering of the tool overlays (see [`crate::app::tools`]).

mod attrs;
mod lists;
mod rename;

use super::draw::{fill, frame, put};
use crate::app::dialog::{Control, Form};
use crate::app::tools::Tool;
use crate::layout::centered;
use crate::style::Styles;
use crate::text;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// Draws `tool` over `area`. Returns the text cursor position, if any.
pub fn render(buf: &mut Buffer, tool: &Tool, styles: &Styles, area: Rect) -> Option<Position> {
    match tool {
        Tool::Rename(d) => rename::render(buf, d, styles, area),
        Tool::EditorRename(_) => {
            busy(
                buf,
                styles,
                area,
                "Rename in editor",
                &["Waiting for the editor…"],
            );
            None
        }
        Tool::Compare(t) => {
            let title = if t.for_sync() {
                "Synchronize folders"
            } else {
                "Compare folders"
            };
            busy(buf, styles, area, title, &["Comparing…", "Esc cancels"]);
            None
        }
        Tool::Sync(d) => {
            lists::sync(buf, d, styles, area);
            None
        }
        Tool::Checksum(t) => {
            lists::checksum(buf, t, styles, area);
            None
        }
        Tool::Verify(t) => {
            lists::verify(buf, t, styles, area);
            None
        }
        Tool::Attrs(t) => attrs::render(buf, t, styles, area),
        Tool::Checkpoint(t) => {
            let root = t.root().display().to_string();
            let taken = format!("{} entries", t.entries());
            busy(
                buf,
                styles,
                area,
                "Checkpoint",
                &[&root, &taken, "Esc cancels"],
            );
            None
        }
        Tool::Scan(_) => {
            busy(
                buf,
                styles,
                area,
                "Changes",
                &["Comparing with the checkpoint…", "Esc cancels"],
            );
            None
        }
        Tool::Changes(d) => {
            lists::changes(buf, d, styles, area);
            None
        }
    }
}

/// A framed box of `width` x `height` (outer size) centred in `area`;
/// returns its inside, with one cell of padding left and right.
fn boxed(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    width: u16,
    height: u16,
    title: &str,
) -> Rect {
    let rect = centered(area, width, height);
    fill(buf, rect, styles.dialog());
    frame(
        buf,
        rect,
        title,
        styles.dialog_border(),
        styles.dialog_border(),
    );
    Rect::new(
        rect.x.saturating_add(2),
        rect.y.saturating_add(1),
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    )
}

/// The whole of `area` as a framed box.
fn full(buf: &mut Buffer, styles: &Styles, area: Rect, title: &str) -> Rect {
    boxed(buf, styles, area, area.width, area.height, title)
}

/// A small box with a few lines of text, for work in progress.
fn busy(buf: &mut Buffer, styles: &Styles, area: Rect, title: &str, lines: &[&str]) {
    let width = lines
        .iter()
        .map(|l| text::width(l))
        .max()
        .unwrap_or(0)
        .max(30) as u16
        + 4;
    let inner = boxed(buf, styles, area, width, lines.len() as u16 + 2, title);
    for (k, line) in lines.iter().enumerate() {
        let y = inner.y + k as u16;
        if y < inner.bottom() {
            let shown = text::center(line, usize::from(inner.width));
            put(buf, inner.x, y, &shown, inner.width, styles.dialog());
        }
    }
}

/// Writes one line of text at row `k` of `inner`, if it is inside.
fn line_at(buf: &mut Buffer, inner: Rect, k: u16, s: &str, style: ratatui::style::Style) {
    if k < inner.height {
        let shown = text::pad_right(s, usize::from(inner.width));
        put(buf, inner.x, inner.y + k, &shown, inner.width, style);
    }
}

/// Draws form control `index` of `form` at `(x, y)` within `width`
/// cells. Returns the text cursor position when it is the focused input.
fn control(
    buf: &mut Buffer,
    styles: &Styles,
    form: &Form,
    index: usize,
    at: Position,
    width: u16,
) -> Option<Position> {
    let focused = form.focus == index;
    let style = if focused {
        styles.focus()
    } else {
        styles.dialog()
    };
    let (x, y) = (at.x, at.y);
    match form.controls.get(index)? {
        Control::Label(label) => {
            put(buf, x, y, label, width, styles.dialog());
            None
        }
        Control::Text { label, line } => {
            let caption = format!("{label} ");
            let after = put(buf, x, y, &caption, width, styles.dialog());
            let field_w = usize::from(width.saturating_sub(after - x));
            let (shown, col) = text::input_window(line.text(), line.cursor(), field_w);
            put(
                buf,
                after,
                y,
                &text::pad_right(&shown, field_w),
                field_w as u16,
                styles.input(),
            );
            (focused && col < field_w).then(|| Position::new(after + col as u16, y))
        }
        Control::Check { label, checked } => {
            let mark = if *checked { "[x] " } else { "[ ] " };
            put(buf, x, y, &format!("{mark}{label}"), width, style);
            None
        }
        Control::Choice {
            label,
            options,
            index,
        } => {
            let value = options.get(*index).copied().unwrap_or("");
            let after = put(buf, x, y, &format!("{label} "), width, styles.dialog());
            let rest = width.saturating_sub(after - x);
            put(buf, after, y, &format!("< {value} >"), rest, style);
            None
        }
    }
}
