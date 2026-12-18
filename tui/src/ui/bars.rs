//! The one-line bars: job status, command line and function-key bar.

use super::draw::{fill, put};
use crate::app::App;
use crate::style::Styles;
use crate::text;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// Draws the status line: a fresh message, the running jobs, or both.
pub fn status(buf: &mut Buffer, app: &App, rect: Rect) {
    let styles = app.styles();
    fill(buf, rect, styles.status());
    let message = app.message();
    let jobs = app.tracker().status_line();
    let (line, style) = match (message, jobs) {
        (Some(m), Some(j)) => (format!("{}  ·  {j}", m.text), styles.status()),
        (Some(m), None) => (
            m.text.clone(),
            if m.error {
                styles.error()
            } else {
                styles.status()
            },
        ),
        (None, Some(j)) => (j, styles.status()),
        (None, None) => return,
    };
    let shown = text::truncate_end(&format!(" {line}"), usize::from(rect.width));
    put(buf, rect.x, rect.y, &shown, rect.width, style);
}

/// Draws the command line with the active directory as prompt. Returns
/// the terminal cursor position.
pub fn command_line(buf: &mut Buffer, app: &App, rect: Rect) -> Option<Position> {
    let styles = app.styles();
    fill(buf, rect, styles.command_line());
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let width = usize::from(rect.width);
    let panel = app.active_panel();
    let place = panel
        .list_title()
        .map_or_else(|| panel.location().to_string(), str::to_owned);
    let prompt = format!(
        "{}> ",
        text::truncate_start(&place, (width / 2).saturating_sub(2))
    );
    let prompt_w = text::width(&prompt);
    let line = app.command_line();
    let field = width.saturating_sub(prompt_w);
    let (shown, col) = text::input_window(line.text(), line.cursor(), field);
    let x = put(
        buf,
        rect.x,
        rect.y,
        &prompt,
        rect.width,
        styles.command_line(),
    );
    put(buf, x, rect.y, &shown, field as u16, styles.command_line());
    let cx = rect.x as usize + prompt_w + col;
    (cx < usize::from(rect.right())).then(|| Position::new(cx as u16, rect.y))
}

/// Draws a function-key bar with `labels` for F1..F12.
pub fn keybar(buf: &mut Buffer, styles: &Styles, rect: Rect, labels: &[&str; 12]) {
    fill(buf, rect, styles.fkey_label());
    let n = labels.len() as u16;
    let slot = rect.width / n;
    let extra = rect.width % n;
    let mut x = rect.x;
    for (i, label) in labels.iter().enumerate() {
        let w = slot + u16::from((i as u16) < extra);
        let num = (i + 1).to_string();
        let after = put(buf, x, rect.y, &num, w, styles.fkey_number());
        let rest = w.saturating_sub(after - x);
        put(
            buf,
            after,
            rect.y,
            text::cut(label, usize::from(rest)),
            rest,
            styles.fkey_label(),
        );
        x = x.saturating_add(w);
    }
}
