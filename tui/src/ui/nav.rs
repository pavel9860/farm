//! The navigation overlays: the bookmarks menu (Ctrl+B), the jump box
//! (Ctrl+G) and the drive menu (Alt+F1/Alt+F2), drawn as framed boxes
//! over the panels.

use super::draw::{fill, frame, put};
use crate::app::{BookmarkMenu, DriveMenu, JumpBox, Overlay};
use crate::layout::centered;
use crate::style::Styles;
use crate::text;
use farm_core::bookmarks::Bookmarks;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// Preferred outer width of the overlays.
const BOX_W: u16 = 76;

/// Draws `overlay` over `area`. Returns the text cursor position, if any.
pub fn render(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    overlay: &mut Overlay,
    bookmarks: &Bookmarks,
) -> Option<Position> {
    match overlay {
        Overlay::Bookmarks(menu) => bookmarks_menu(buf, styles, area, menu, bookmarks),
        Overlay::Jump(jump) => jump_box(buf, styles, area, jump),
        Overlay::Drives(menu) => {
            drive_menu(buf, styles, area, menu);
            None
        }
    }
}

/// The framed box and its inner rectangle for `rows` content rows.
fn open_box(buf: &mut Buffer, styles: &Styles, area: Rect, rows: usize, title: &str) -> Rect {
    let height = u16::try_from(rows.saturating_add(2)).unwrap_or(u16::MAX);
    let rect = centered(area, BOX_W.min(area.width), height);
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

/// Keeps `cursor` inside the `height` rows starting at `*scroll`.
fn follow(scroll: &mut usize, cursor: usize, height: usize) {
    if cursor < *scroll {
        *scroll = cursor;
    } else if height > 0 && cursor >= *scroll + height {
        *scroll = cursor + 1 - height;
    }
}

fn bookmarks_menu(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    menu: &mut BookmarkMenu,
    bookmarks: &Bookmarks,
) -> Option<Position> {
    let items = bookmarks.items();
    let inner = open_box(buf, styles, area, items.len().max(1) + 1, "Bookmarks");
    if inner.height == 0 || inner.width == 0 {
        return None;
    }
    let w = usize::from(inner.width);
    let list_h = usize::from(inner.height.saturating_sub(1)).max(1);
    let hint = "Enter go · 0-9 go · Ins add · Del remove · F4 label";
    let hint_y = inner.bottom().saturating_sub(1);
    if items.is_empty() {
        let empty = "No bookmarks. Ins adds the current folder.";
        put(buf, inner.x, inner.y, empty, inner.width, styles.dialog());
    }
    let at = menu.cursor();
    follow(&mut menu.scroll, at, list_h);
    let label_w = items
        .iter()
        .map(|b| text::width(&b.label))
        .max()
        .unwrap_or(0)
        .min(w / 3);
    let mut cursor_pos = None;
    for (k, b) in items.iter().enumerate().skip(menu.scroll).take(list_h) {
        let y = inner.y + (k - menu.scroll) as u16;
        if y >= hint_y && inner.height > 1 {
            break;
        }
        let key = b.key.map_or_else(|| "  ".to_owned(), |k| format!("{k} "));
        let label = text::pad_right(
            &text::truncate_end(&text::sanitize(&b.label), label_w),
            label_w,
        );
        let gap = if label_w > 0 { "  " } else { "" };
        let prefix = format!("{key}{label}{gap}");
        let path_w = w.saturating_sub(text::width(&prefix));
        let path = text::truncate_start(&text::sanitize(&b.path.display().to_string()), path_w);
        let mut style = if menu.is_missing(&b.path) {
            styles.dim()
        } else {
            styles.dialog()
        };
        if k == menu.cursor() {
            style = styles.focus();
        }
        let line = text::pad_right(&format!("{prefix}{path}"), w);
        put(buf, inner.x, y, &line, inner.width, style);
        if k == menu.cursor()
            && let Some(edit) = menu.editing()
        {
            let x = inner.x + text::width(&key) as u16;
            let field = usize::from(inner.width)
                .saturating_sub(text::width(&key))
                .max(1);
            let (shown, col) = text::input_window(edit.text(), edit.cursor(), field);
            put(
                buf,
                x,
                y,
                &text::pad_right(&shown, field),
                field as u16,
                styles.input(),
            );
            cursor_pos = Some(Position::new(x + col as u16, y));
        }
    }
    if inner.height > 1 {
        let hint = if menu.editing().is_some() {
            "Enter save label · Esc cancel"
        } else {
            hint
        };
        put(
            buf,
            inner.x,
            hint_y,
            &text::truncate_end(hint, w),
            inner.width,
            styles.dim(),
        );
    }
    cursor_pos
}

fn jump_box(buf: &mut Buffer, styles: &Styles, area: Rect, jump: &mut JumpBox) -> Option<Position> {
    let want = jump.results().len().clamp(1, 12) + 2;
    let inner = open_box(buf, styles, area, want, "Jump to folder");
    if inner.height == 0 || inner.width == 0 {
        return None;
    }
    let w = usize::from(inner.width);
    let (shown, col) = text::input_window(jump.query().text(), jump.query().cursor(), w);
    put(
        buf,
        inner.x,
        inner.y,
        &text::pad_right(&shown, w),
        inner.width,
        styles.input(),
    );
    let cursor = Position::new(inner.x + col as u16, inner.y);
    let list = Rect::new(
        inner.x,
        inner.y.saturating_add(1),
        inner.width,
        inner.height.saturating_sub(2),
    );
    let list_h = usize::from(list.height);
    if jump.results().is_empty() && list_h > 0 {
        let none = if jump.query().is_empty() {
            "No folders visited yet."
        } else {
            "No folder matches all the words."
        };
        put(buf, list.x, list.y, none, list.width, styles.dim());
    }
    let at = jump.cursor();
    follow(&mut jump.scroll, at, list_h);
    for (k, m) in jump
        .results()
        .iter()
        .enumerate()
        .skip(jump.scroll)
        .take(list_h)
    {
        let y = list.y + (k - jump.scroll) as u16;
        let path = text::truncate_start(&text::sanitize(&m.path.display().to_string()), w);
        let style = if k == jump.cursor() {
            styles.focus()
        } else {
            styles.dialog()
        };
        put(
            buf,
            list.x,
            y,
            &text::pad_right(&path, w),
            list.width,
            style,
        );
    }
    if inner.height > 1 {
        let hint = "Type words · Enter jump · Esc close";
        let y = inner.bottom() - 1;
        put(
            buf,
            inner.x,
            y,
            &text::truncate_end(hint, w),
            inner.width,
            styles.dim(),
        );
    }
    Some(cursor)
}

fn drive_menu(buf: &mut Buffer, styles: &Styles, area: Rect, menu: &mut DriveMenu) {
    let count = menu.drives().len();
    let title = if menu.target() == 0 {
        "Left panel: drive"
    } else {
        "Right panel: drive"
    };
    let inner = open_box(buf, styles, area, count.max(1) + 1, title);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let w = usize::from(inner.width);
    let list_h = usize::from(inner.height.saturating_sub(1)).max(1);
    let at = menu.cursor();
    follow(&mut menu.scroll, at, list_h);
    let scroll = menu.scroll;
    let drives = menu.drives();
    if drives.is_empty() {
        let text = if menu.loading() {
            "Reading drives…"
        } else {
            "No drives found."
        };
        put(buf, inner.x, inner.y, text, inner.width, styles.dim());
    }
    let label_w = drives
        .iter()
        .map(|d| text::width(&d.label))
        .max()
        .unwrap_or(0)
        .min(w / 2);
    let hint_y = inner.bottom().saturating_sub(1);
    for (k, d) in drives.iter().enumerate().skip(scroll).take(list_h) {
        let y = inner.y + (k - menu.scroll) as u16;
        if y >= hint_y && inner.height > 1 {
            break;
        }
        let key = d
            .hotkey
            .map_or_else(|| "  ".to_owned(), |c| format!("{c} "));
        let label = text::pad_right(
            &text::truncate_start(&text::sanitize(&d.label), label_w),
            label_w,
        );
        let prefix = format!("{key}{label}  ");
        let detail_w = w.saturating_sub(text::width(&prefix));
        let detail = text::truncate_start(&text::sanitize(&d.detail), detail_w);
        let style = if k == at {
            styles.focus()
        } else {
            styles.dialog()
        };
        let line = text::pad_right(&format!("{prefix}{detail}"), w);
        put(buf, inner.x, y, &line, inner.width, style);
    }
    if inner.height > 1 {
        let hint = "Enter or key go · Alt+F1/F2 other panel · Esc close";
        put(
            buf,
            inner.x,
            hint_y,
            &text::truncate_end(hint, w),
            inner.width,
            styles.dim(),
        );
    }
}
