//! The full-screen viewer and the rows of a [`FileViewer`], also used by
//! quick view.

use super::bars::keybar;
use super::draw::{fill, put};
use crate::app::ViewerScreen;
use crate::style::Styles;
use crate::text;
use farm_core::viewer::{Encoding, FileViewer, SyntaxStatus, ViewMode, ViewRow};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

fn encoding_name(e: Encoding) -> &'static str {
    match e {
        Encoding::Utf8 => "UTF-8",
        Encoding::Utf8Bom => "UTF-8 BOM",
        Encoding::Utf16Le => "UTF-16LE",
        Encoding::Utf16Be => "UTF-16BE",
    }
}

/// Draws the rows of `viewer` into `rect` with the panel style, syntax
/// colours and the search highlight; I/O errors are shown in place.
pub fn rows(buf: &mut Buffer, viewer: &mut FileViewer, rect: Rect, styles: &Styles) {
    let base = styles.panel();
    fill(buf, rect, base);
    match viewer.visible(rect.height, rect.width) {
        Ok(rows) => {
            for (k, row) in rows.iter().enumerate() {
                let y = rect.y + k as u16;
                draw_row(buf, rect.x, y, rect.width, row, base, styles);
            }
        }
        Err(err) => {
            put(buf, rect.x, rect.y, &err.to_string(), rect.width, base);
        }
    }
}

/// Splits `row` into runs of one style: the search highlight wins over
/// syntax roles, which patch `base`.
fn runs<'r>(row: &'r ViewRow, base: Style, styles: &Styles) -> Vec<(&'r str, Style)> {
    let style_at = |i: usize| {
        if row.highlight.as_ref().is_some_and(|h| h.contains(&i)) {
            return styles.highlight();
        }
        let k = row.styles.partition_point(|(r, _)| r.end <= i);
        match row.styles.get(k) {
            Some((r, role)) if r.contains(&i) => styles.syntax(base, *role),
            _ => base,
        }
    };
    let mut out: Vec<(&str, Style)> = Vec::new();
    let mut start = 0;
    let mut current = None;
    for (i, _) in row.text.char_indices() {
        let style = style_at(i);
        match current {
            Some(c) if c == style => {}
            Some(c) => {
                out.push((&row.text[start..i], c));
                start = i;
                current = Some(style);
            }
            None => current = Some(style),
        }
    }
    if let Some(c) = current {
        out.push((&row.text[start..], c));
    }
    out
}

fn draw_row(buf: &mut Buffer, x: u16, y: u16, w: u16, row: &ViewRow, base: Style, styles: &Styles) {
    let end = x.saturating_add(w);
    let mut cx = x;
    for (part, style) in runs(row, base, styles) {
        if cx >= end {
            break;
        }
        cx = put(buf, cx, y, part, end - cx, style);
    }
}

/// Short status of highlighting for the status line, if it is on.
fn syntax_label(status: &SyntaxStatus) -> Option<String> {
    match status {
        SyntaxStatus::Off => None,
        SyntaxStatus::Loading => Some("syntax…".into()),
        SyntaxStatus::Active(name) => Some(name.clone()),
        SyntaxStatus::Plain(why) if why == "plain text" => None,
        SyntaxStatus::Plain(why) => Some(format!("plain: {why}")),
    }
}

/// Draws the viewer screen: status line, text, key bar.
pub fn render(buf: &mut Buffer, screen: &mut ViewerScreen, styles: &Styles, area: Rect) {
    if area.height == 0 {
        return;
    }
    let content = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(2),
    );
    rows(buf, screen.viewer_mut(), content, styles);

    let viewer = screen.viewer();
    let name = screen.path().file_name().map_or_else(
        || screen.path().display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mode = match viewer.mode() {
        ViewMode::Hex => "hex",
        ViewMode::Text { wrap: true } => "text, wrap",
        ViewMode::Text { wrap: false } => "text",
    };
    let mut right = format!("{}  {mode}", encoding_name(viewer.encoding()));
    if viewer.mode() != ViewMode::Hex
        && let Some(label) = syntax_label(&viewer.syntax_status())
    {
        right = format!("{label}  {right}");
    }
    if viewer.screen_lossy() {
        right.push_str("  lossy");
    }
    if viewer.follow() {
        right.push_str("  FOLLOW");
    }
    right.push_str(&format!("  {:>3}%", viewer.position_percent()));
    if let Some(notice) = screen.status() {
        right = format!("{notice}  │  {right}");
    }
    let w = usize::from(area.width);
    let right = text::truncate_start(&right, w.saturating_sub(4));
    let right_w = text::width(&right);
    let left = text::pad_right(&format!(" {name}"), w.saturating_sub(right_w + 1));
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

    if area.height >= 2 {
        let wrap = if matches!(viewer.mode(), ViewMode::Text { wrap: true }) {
            "Unwrap"
        } else {
            "Wrap"
        };
        let hex = if viewer.mode() == ViewMode::Hex {
            "Text"
        } else {
            "Hex"
        };
        let syntax = if viewer.syntax_status() == SyntaxStatus::Off {
            "Syntax"
        } else {
            "Plain"
        };
        let labels = [
            "", wrap, "Quit", hex, syntax, "", "Search", "", "", "Quit", "", "",
        ];
        let bar = Rect::new(area.x, area.bottom() - 1, area.width, 1);
        keybar(buf, styles, bar, &labels);
    }
}
