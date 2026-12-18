//! Drawing the built-in editor.

use super::draw::{fill, put};
use crate::app::{EditorScreen, cells};
use crate::style::Styles;
use crate::text;
use farm_core::textedit_syntax::role_at;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// Draws the editor into `area` and returns the cursor position.
pub fn render(
    buf: &mut Buffer,
    e: &mut EditorScreen,
    styles: &Styles,
    area: Rect,
) -> Option<Position> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let rows = usize::from(area.height.saturating_sub(1));
    let cols = usize::from(area.width);
    let cursor_x = e.follow_cursor(rows, cols);
    let (row, col) = e.buf.cursor();

    if let Some(from) = e.buf.take_dirty_from()
        && let Some(h) = e.highlighter.as_mut()
    {
        h.invalidate(from);
    }
    let runs = match e.highlighter.as_mut() {
        Some(h) => h.rows(e.buf.lines(), e.top, rows),
        None => Vec::new(),
    };
    let selection = e.buf.selection();
    let hint = e
        .notice()
        .map_or_else(|| "F2 Save  F7 Find  Esc Quit".to_owned(), str::to_owned);
    let right = format!(
        "{hint}  │  {}  │  Ln {}/{}  Col {}",
        e.info(),
        row + 1,
        e.buf.lines().len(),
        col + 1
    );
    let right = text::truncate_start(&right, cols.saturating_sub(4));
    let left = text::pad_right(
        &format!(" {}", e.title()),
        cols.saturating_sub(text::width(&right) + 1),
    );
    let status = Rect::new(area.x, area.y, area.width, 1);
    fill(buf, status, styles.status());
    put(
        buf,
        area.x,
        area.y,
        &format!("{left} {right}"),
        area.width,
        styles.status(),
    );

    for i in 0..rows {
        let y = area.y + 1 + i as u16;
        let Some(line) = e.buf.lines().get(e.top + i) else {
            break;
        };
        let base = styles.screen();
        let row_runs = runs.get(i);
        let here = e.top + i;
        for cell in cells(line, e.left, cols) {
            let mut style = base;
            if let Some(role) = row_runs.and_then(|r| role_at(r, cell.byte)) {
                style = styles.syntax(base, role);
            }
            let selected =
                selection.is_some_and(|(a, b)| (here, cell.col) >= a && (here, cell.col) < b);
            if selected {
                style = styles.cursor();
            }
            if let Some(c) = buf.cell_mut((area.x + cell.x as u16, y)) {
                c.set_symbol(&cell.text).set_style(style);
            }
        }
    }
    let y = area.y + 1 + (row.saturating_sub(e.top)) as u16;
    let x = area.x + cursor_x.saturating_sub(e.left) as u16;
    (y < area.bottom() && x < area.right()).then(|| Position::new(x, y))
}
