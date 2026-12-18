//! The attributes dialog.

use super::{boxed, busy, line_at};
use crate::app::tools::attrs::{
    AttrsDialog, AttrsPhase, AttrsTool, FOCUS_GROUP, FOCUS_OWNER, FOCUS_RECURSIVE, FOCUS_TIME, Tri,
};
use crate::style::Styles;
use crate::text;
use crate::ui::draw::put;
use farm_core::command_line::CommandLine;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

const WIDTH: u16 = 52;
const LABEL_W: u16 = 10;
const COLUMN_W: u16 = 8;

pub fn render(buf: &mut Buffer, t: &AttrsTool, styles: &Styles, area: Rect) -> Option<Position> {
    match &t.phase {
        AttrsPhase::Loading(_) => {
            busy(buf, styles, area, "Attributes", &["Reading attributes…"]);
            None
        }
        AttrsPhase::Applying(_) => {
            busy(buf, styles, area, "Attributes", &["Applying…"]);
            None
        }
        AttrsPhase::Edit(d) => dialog(buf, d, styles, area),
    }
}

fn mark(tri: Tri) -> &'static str {
    match tri {
        Tri::On => "[x]",
        Tri::Off => "[ ]",
        Tri::Mixed => "[?]",
    }
}

fn dialog(buf: &mut Buffer, d: &AttrsDialog, styles: &Styles, area: Rect) -> Option<Position> {
    let owner_rows = if cfg!(unix) { 2 } else { 0 };
    let height = 11 + owner_rows + u16::from(d.has_dirs);
    let inner = boxed(buf, styles, area, WIDTH, height + 2, "Attributes");
    if inner.width == 0 || inner.height == 0 {
        return None;
    }
    let style_of = |focus: usize| {
        if d.focus == focus {
            styles.focus()
        } else {
            styles.dialog()
        }
    };
    let mut row = 0u16;
    let next = |row: &mut u16| {
        let y = inner.y + *row;
        *row += 1;
        (y < inner.bottom()).then_some(y)
    };
    let mut summary = format!("{} item(s)", d.count);
    if d.unreadable > 0 {
        summary.push_str(&format!(", {} unreadable", d.unreadable));
    }
    line_at(buf, inner, 0, &summary, styles.dialog());
    next(&mut row);
    if let Some(y) = next(&mut row) {
        let header = format!(
            "{}{}{}{}",
            " ".repeat(usize::from(LABEL_W)),
            text::pad_right("Read", usize::from(COLUMN_W)),
            text::pad_right("Write", usize::from(COLUMN_W)),
            "Execute"
        );
        put(buf, inner.x, y, &header, inner.width, styles.header());
    }
    for (who, label) in ["User", "Group", "Others"].iter().enumerate() {
        let Some(y) = next(&mut row) else { break };
        put(buf, inner.x, y, label, LABEL_W, styles.dialog());
        for col in 0..3 {
            let i = who * 3 + col;
            let x = inner.x + LABEL_W + COLUMN_W * col as u16;
            if x < inner.right() {
                put(buf, x, y, mark(d.bits[i]), inner.right() - x, style_of(i));
            }
        }
    }
    if let Some(y) = next(&mut row) {
        let mut x = inner.x;
        for (k, label) in ["Set UID", "Set GID", "Sticky"].iter().enumerate() {
            let i = 9 + k;
            let cell = format!("{} {label}", mark(d.bits[i]));
            if x < inner.right() {
                put(buf, x, y, &cell, inner.right() - x, style_of(i));
            }
            x = x.saturating_add(text::width(&cell) as u16 + 3);
        }
    }
    next(&mut row);
    let mut cursor = None;
    let mut field = |row: &mut u16, label: &str, line: &CommandLine, focus: usize| {
        let y = next(row)?;
        put(buf, inner.x, y, label, LABEL_W, styles.dialog());
        let x = inner.x + LABEL_W.min(inner.width);
        let w = usize::from(inner.right().saturating_sub(x));
        let (shown, col) = text::input_window(line.text(), line.cursor(), w);
        put(
            buf,
            x,
            y,
            &text::pad_right(&shown, w),
            w as u16,
            styles.input(),
        );
        (d.focus == focus && col < w).then(|| Position::new(x + col as u16, y))
    };
    cursor = cursor.or(field(&mut row, "Modified", &d.mtime, FOCUS_TIME));
    if cfg!(unix) {
        cursor = cursor.or(field(&mut row, "Owner", &d.owner, FOCUS_OWNER));
        cursor = cursor.or(field(&mut row, "Group", &d.group, FOCUS_GROUP));
    }
    if d.has_dirs
        && let Some(y) = next(&mut row)
    {
        let check = if d.recursive { "[x]" } else { "[ ]" };
        let label = format!("{check} Also inside folders");
        put(
            buf,
            inner.x,
            y,
            &label,
            inner.width,
            style_of(FOCUS_RECURSIVE),
        );
    }
    next(&mut row);
    let (message, style) = match &d.error {
        Some(err) => (err.as_str(), styles.error()),
        None => ("[?] mixed: left as is unless changed", styles.dim()),
    };
    line_at(buf, inner, row, message, style);
    row += 1;
    line_at(
        buf,
        inner,
        row,
        "Enter OK · Esc Cancel · Space Toggle",
        styles.dim(),
    );
    cursor
}
