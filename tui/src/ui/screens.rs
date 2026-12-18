//! Full screens other than the panels and the viewer: help, jobs, find
//! results.

use super::draw::{fill, put};
use crate::app::FindScreen;
use crate::app::jobs::JobView;
use crate::style::Styles;
use crate::text;
use farm_core::view::format_size;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};

fn title_bar(buf: &mut Buffer, styles: &Styles, area: Rect, title: &str) {
    let bar = Rect::new(area.x, area.y, area.width, area.height.min(1));
    fill(buf, bar, styles.status());
    put(
        buf,
        area.x,
        area.y,
        &format!(" {title}"),
        area.width,
        styles.status(),
    );
}

/// F1: the key list, scrolled by `scroll` lines.
pub fn help(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    lines: &[(String, String)],
    scroll: usize,
) {
    fill(buf, area, styles.panel());
    title_bar(buf, styles, area, "farm keys — Esc closes, arrows scroll");
    let key_w = 34usize.min(usize::from(area.width) / 2);
    for (k, (key, what)) in lines
        .iter()
        .skip(scroll)
        .take(usize::from(area.height.saturating_sub(1)))
        .enumerate()
    {
        let y = area.y + 1 + k as u16;
        if key.is_empty() {
            put(
                buf,
                area.x + 1,
                y,
                what,
                area.width.saturating_sub(1),
                styles.header(),
            );
        } else {
            let line = format!("  {}{what}", text::pad_right(key, key_w));
            put(buf, area.x, y, &line, area.width, styles.panel());
        }
    }
}

/// `[#####-----]` of `width` cells for `percent`.
pub fn progress_bar(percent: Option<u8>, width: usize) -> String {
    let inner = width.saturating_sub(2);
    let filled = percent.map_or(0, |p| usize::from(p.min(100)) * inner / 100);
    format!("[{}{}]", "#".repeat(filled), "-".repeat(inner - filled))
}

fn job_lines(view: &JobView, width: usize) -> [String; 2] {
    let pct = view
        .percent()
        .map_or_else(|| "  …".to_owned(), |p| format!("{p:>3}%"));
    let bar = progress_bar(view.percent(), (width / 2).max(4));
    let p = &view.progress;
    let detail = format!(
        "{bar} {pct}  {}/{} files  {}/{}",
        p.files_done,
        p.files_total,
        format_size(p.bytes_done),
        format_size(p.bytes_total)
    );
    [text::truncate_end(&view.summary(), width), detail]
}

/// F12: running jobs with progress bars, the errors of finished jobs, then
/// the actions Ctrl+Z can undo (`undo`, newest first).
pub fn jobs(
    buf: &mut Buffer,
    styles: &Styles,
    area: Rect,
    tracker: &crate::app::jobs::JobTracker,
    cursor: usize,
    undo: &[String],
) {
    fill(buf, area, styles.panel());
    title_bar(
        buf,
        styles,
        area,
        "Background jobs — Del cancels the highlighted job, Esc closes",
    );
    let width = usize::from(area.width.saturating_sub(2));
    let mut lines: Vec<(String, bool, bool)> = Vec::new();
    for (k, (_, view)) in tracker.active().enumerate() {
        for line in job_lines(view, width) {
            lines.push((line, k == cursor, false));
        }
    }
    if lines.is_empty() {
        lines.push(("No running jobs.".into(), false, false));
    }
    if !tracker.failed().is_empty() {
        lines.push((String::new(), false, false));
        lines.push(("Finished with errors:".into(), false, true));
        for job in tracker.failed() {
            lines.push((job.summary(), false, false));
            for (path, err) in &job.report.errors {
                lines.push((format!("    {}: {err}", path.display()), false, false));
            }
        }
    }
    if !undo.is_empty() {
        lines.push((String::new(), false, false));
        lines.push((
            "Undo history (Ctrl+Z undoes the first):".into(),
            false,
            true,
        ));
        lines.extend(undo.iter().map(|l| (format!("  {l}"), false, false)));
    }
    let visible = usize::from(area.height.saturating_sub(1));
    let first_cursor_line = cursor * 2;
    let start = (first_cursor_line + 2).saturating_sub(visible);
    for (k, (line, highlighted, header)) in lines.iter().skip(start).take(visible).enumerate() {
        let style = match (highlighted, header) {
            (true, _) => styles.cursor(),
            (_, true) => styles.header(),
            _ => styles.panel(),
        };
        let y = area.y + 1 + k as u16;
        put(
            buf,
            area.x + 1,
            y,
            &text::pad_right(line, width),
            area.width.saturating_sub(1),
            style,
        );
    }
}

fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root)
        .map_or_else(|_| path.to_path_buf(), Path::to_path_buf)
}

/// Alt+F7 results.
pub fn find(buf: &mut Buffer, styles: &Styles, area: Rect, screen: &mut FindScreen) {
    fill(buf, area, styles.panel());
    let state = match screen.summary() {
        None => format!("searching… {} found", screen.results().len()),
        Some(s) if s.cancelled => format!("{} found, stopped", screen.results().len()),
        Some(s) => format!(
            "{} found in {} folders",
            screen.results().len(),
            s.dirs_scanned
        ),
    };
    let title = format!(
        "Find {} in {} — {state} — Enter goes to file, P shows in panel, Esc closes",
        screen.description(),
        screen.root().display()
    );
    title_bar(buf, styles, area, &title);
    let height = usize::from(area.height.saturating_sub(1));
    if height == 0 {
        return;
    }
    let cursor = screen.cursor();
    if cursor < screen.scroll {
        screen.scroll = cursor;
    } else if cursor >= screen.scroll + height {
        screen.scroll = cursor + 1 - height;
    }
    let width = usize::from(area.width.saturating_sub(1));
    for (k, path) in screen
        .results()
        .iter()
        .enumerate()
        .skip(screen.scroll)
        .take(height)
    {
        let style = if k == cursor {
            styles.cursor()
        } else {
            styles.panel()
        };
        let shown = relative(screen.root(), path).display().to_string();
        let y = area.y + 1 + (k - screen.scroll) as u16;
        put(
            buf,
            area.x + 1,
            y,
            &text::pad_right(&shown, width),
            area.width.saturating_sub(1),
            style,
        );
    }
}
