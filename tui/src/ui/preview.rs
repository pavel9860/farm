//! The Ctrl+Q quick-view panel: text with syntax colours, images, folder
//! summaries.

use super::draw::{fill, frame, put};
use super::viewer;
use crate::app::preview::{Drawing, ImagePreview, ImageState};
use crate::app::{QuickView, QuickViewContent};
use crate::style::Styles;
use crate::theme::{ColorCapability, ColorMode, degrade_color};
use farm_core::view::format_size;
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Color;
use ratatui::widgets::Widget;
use ratatui_image::Image;
use ratatui_image::picker::ProtocolType;
use std::path::PathBuf;

/// Ctrl+Q: the inactive panel previews `target`. `graphics` is false
/// while something is drawn over the panels (a dialog, a menu): terminal
/// graphics would paint over it, so only half blocks are drawn then.
pub fn quick_view(
    buf: &mut Buffer,
    styles: &Styles,
    rect: Rect,
    qv: &mut QuickView,
    target: Option<(PathBuf, bool)>,
    graphics: bool,
) {
    fill(buf, rect, styles.panel());
    frame(
        buf,
        rect,
        "Quick view",
        styles.border(false),
        styles.title(false),
    );
    let inner = Rect::new(
        rect.x.saturating_add(1),
        rect.y.saturating_add(1),
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    );
    let name = target
        .as_ref()
        .and_then(|(p, _)| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let color = qv.options().color;
    let content = qv.content_for(target.as_ref().map(|(p, d)| (p.as_path(), *d)));
    let w = inner.width;
    match content {
        QuickViewContent::Empty => {}
        QuickViewContent::File(v) => viewer::rows(buf, v, inner, styles),
        QuickViewContent::Extracting(_) => {
            put(buf, inner.x, inner.y, "extracting text…", w, styles.dim());
        }
        QuickViewContent::Summarizing(_) => {
            put(buf, inner.x, inner.y, "reading folder…", w, styles.dim());
        }
        QuickViewContent::Image(img) => image(buf, styles, inner, img, color, graphics),
        QuickViewContent::Dir { items, bytes } => {
            let lines = [
                format!("Folder: {name}"),
                format!("{items} items"),
                format!("{} in files", format_size(*bytes)),
            ];
            for (k, line) in lines.iter().enumerate().take(usize::from(inner.height)) {
                put(buf, inner.x, inner.y + k as u16, line, w, styles.panel());
            }
        }
        QuickViewContent::Error(err) => {
            put(
                buf,
                inner.x,
                inner.y,
                &format!("{name}: {err}"),
                w,
                styles.panel(),
            );
        }
    }
}

/// F3 on an image: a title line, then the picture over the rest.
pub fn image_screen(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    screen: &mut crate::app::ImageScreen,
    color: ColorMode,
    graphics: bool,
) {
    if area.height < 2 {
        return;
    }
    let (n, total) = screen.place();
    let name = screen
        .path()
        .file_name()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let title = Rect::new(area.x, area.y, area.width, 1);
    fill(buf, title, styles.status());
    put(
        buf,
        area.x,
        area.y,
        &format!(" {name}  │  {n}/{total}  │  Space/Backspace: next/previous  Esc: close"),
        area.width,
        styles.status(),
    );
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    image(buf, styles, body, &mut screen.preview, color, graphics);
}

fn protocol_name(p: ProtocolType) -> &'static str {
    match p {
        ProtocolType::Halfblocks => "half blocks",
        ProtocolType::Sixel => "sixel",
        ProtocolType::Kitty => "kitty",
        ProtocolType::Iterm2 => "iTerm2",
    }
}

/// An image above a one-line caption (format, size, protocol).
fn image(
    buf: &mut Buffer,
    styles: &Styles,
    inner: Rect,
    img: &mut ImagePreview,
    color: ColorMode,
    graphics: bool,
) {
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let caption = match img.state() {
        ImageState::Decoding => "decoding…".to_owned(),
        ImageState::Failed(err) => format!("cannot show image: {err}"),
        ImageState::Ready(info) => format!(
            "{} {}×{}  {}",
            info.format,
            info.width,
            info.height,
            protocol_name(img.protocol_type())
        ),
    };
    let caption_y = inner.bottom() - 1;
    put(buf, inner.x, caption_y, &caption, inner.width, styles.dim());
    let area = Rect::new(inner.x, inner.y, inner.width, inner.height - 1);
    if area.height == 0 {
        return;
    }
    let halfblocks = img.protocol_type() == ProtocolType::Halfblocks;
    if !graphics && !halfblocks {
        return;
    }
    match img.for_size(Size::new(area.width, area.height)) {
        Some(Drawing::Protocol(protocol)) => Image::new(protocol).render(area, buf),
        Some(Drawing::Blocks(blocks)) => {
            blocks.render(area, buf);
            if let ColorMode::Color(cap) = color {
                degrade_cells(buf, area, cap);
            }
        }
        None => {}
    }
}

/// Maps the RGB colours half blocks draw with onto what the terminal shows.
fn degrade_cells(buf: &mut Buffer, area: Rect, cap: ColorCapability) {
    if cap == ColorCapability::Truecolor {
        return;
    }
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                if matches!(cell.fg, Color::Rgb(..)) {
                    cell.fg = degrade_color(cell.fg, cap);
                }
                if matches!(cell.bg, Color::Rgb(..)) {
                    cell.bg = degrade_color(cell.bg, cap);
                }
            }
        }
    }
}
