//! The tree view (Alt+F10), drawn in place of a panel.

use super::draw::{fill, frame, put, separator};
use crate::app::TreeScreen;
use crate::layout::panel_layout;
use crate::style::Styles;
use crate::text;
use farm_core::tree::{LoadState, TreeRow};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// The marker before a node's name.
fn marker(row: &TreeRow<'_>) -> &'static str {
    if row.cycle {
        return "↺ ";
    }
    match row.state {
        LoadState::Loading => "… ",
        LoadState::Failed(_) => "! ",
        _ if row.empty => "  ",
        _ if row.expanded => "▾ ",
        _ => "▸ ",
    }
}

/// Draws the tree into the panel rectangle `rect`. Returns where the
/// terminal cursor goes while type-to-search is active.
pub fn render(
    buf: &mut Buffer,
    styles: &Styles,
    rect: Rect,
    screen: &mut TreeScreen,
    active: bool,
) -> Option<Position> {
    fill(buf, rect, styles.panel());
    frame(
        buf,
        rect,
        "Tree",
        styles.border(active),
        styles.title(active),
    );
    let layout = panel_layout(rect);
    let list = layout.list;
    let height = usize::from(list.height);
    let tree = screen.tree();
    let cursor = tree.cursor();
    let mut scroll = screen.scroll.min(tree.len().saturating_sub(1));
    if cursor < scroll {
        scroll = cursor;
    } else if height > 0 && cursor >= scroll + height {
        scroll = cursor + 1 - height;
    }
    let w = usize::from(list.width);
    for (k, row) in tree.rows().enumerate().skip(scroll).take(height) {
        let y = list.y + (k - scroll) as u16;
        let indent = "  ".repeat(row.depth.min(w / 2));
        let mut name = text::sanitize(row.name).into_owned();
        if row.symlink {
            name.push('@');
        }
        let line = text::pad_right(&format!("{indent}{}{name}", marker(&row)), w);
        let style = if active && k == cursor {
            styles.cursor()
        } else {
            styles.directory()
        };
        put(buf, list.x, y, &line, list.width, style);
    }
    if let Some(header) = layout.header {
        let caption = text::center("Folders", usize::from(header.width));
        put(
            buf,
            header.x,
            header.y,
            &caption,
            header.width,
            styles.header(),
        );
    }
    if let Some(sep) = layout.separator {
        separator(buf, sep, styles.border(active));
    }
    let info = layout.info?;
    let iw = usize::from(info.width);
    if let Some(query) = screen.search() {
        let label = "Search: ";
        let (shown, col) =
            text::input_window(query, query.len(), iw.saturating_sub(label.len() + 1));
        let line = text::pad_right(&format!("{label}{shown}"), iw);
        put(buf, info.x, info.y, &line, info.width, styles.focus());
        screen.scroll = scroll;
        return Some(Position::new(info.x + (label.len() + col) as u16, info.y));
    }
    let selected = tree
        .selected_path()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let line = text::pad_right(&text::truncate_start(&text::sanitize(&selected), iw), iw);
    put(buf, info.x, info.y, &line, info.width, styles.panel());
    screen.scroll = scroll;
    None
}
