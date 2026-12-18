//! One file panel: frame, title, column header, rows, info line and the
//! quick-search box.

use super::draw::{fill, frame, put, separator};
use crate::app::{App, CHANGE_HIGHLIGHT};
use crate::layout::{brief_columns, panel_layout};
use crate::settings::{DateFormat, Highlighter, format_date};
use crate::style::Styles;
use crate::text;
use farm_core::config::DEFAULT_DATE_FORMAT;
use farm_core::entry::{EntryKind, PanelEntry};
use farm_core::git::{DirStatus, GitMark};
use farm_core::panel::PanelState;
use farm_core::view::{Column, ViewMode, columns_for, format_mode, format_size};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::time::{Instant, SystemTime};

const SIZE_W: u16 = 7;
const PERM_W: u16 = 10;
const GIT_W: u16 = 2;
/// Narrowest name column before trailing columns are dropped.
const MIN_NAME_W: u16 = 8;

/// `yyyy-mm-dd hh:mm` in local time, or blanks when unknown.
pub fn format_time(t: Option<SystemTime>) -> String {
    format_date(DEFAULT_DATE_FORMAT, t)
}

/// The size column text: `<UP>`, `<DIR>`, `<LINK>` or a formatted size.
pub fn size_text(entry: &PanelEntry) -> String {
    sized_text(entry, None)
}

/// Like [`size_text`], with a directory's computed recursive size shown
/// in place of `<DIR>`.
fn sized_text(entry: &PanelEntry, computed: Option<u64>) -> String {
    if let Some(bytes) = computed {
        return format_size(bytes);
    }
    if entry.is_parent {
        return "<UP>".into();
    }
    match entry.kind {
        EntryKind::Dir => "<DIR>".into(),
        EntryKind::Symlink {
            target_is_dir: true,
            ..
        } => "<LINK>".into(),
        _ => format_size(entry.size),
    }
}

fn header_name(column: Column) -> &'static str {
    match column {
        Column::Name => "Name",
        Column::Size => "Size",
        Column::Modified => "Date",
        Column::Permissions => "Perm",
        Column::Git => "Gi",
    }
}

fn fixed_width(column: Column, date_w: u16) -> u16 {
    match column {
        Column::Name => 0,
        Column::Size => SIZE_W,
        Column::Modified => date_w,
        Column::Permissions => PERM_W,
        Column::Git => GIT_W,
    }
}

/// Columns and their widths for a list `width` cells wide with a date
/// column `date_w` wide, plus the git column after the name when `git`,
/// dropping trailing columns until the name column is usable.
fn fit_columns(mode: ViewMode, width: u16, date_w: u16, git: bool) -> Vec<(Column, u16)> {
    let mut cols: Vec<Column> = columns_for(mode).to_vec();
    if git {
        cols.insert(1, Column::Git);
    }
    loop {
        let fixed: u16 = cols
            .iter()
            .skip(1)
            .map(|c| fixed_width(*c, date_w).saturating_add(1))
            .fold(0, u16::saturating_add);
        let name_w = width.saturating_sub(fixed);
        if name_w >= MIN_NAME_W || cols.len() == 1 {
            let mut out = vec![(Column::Name, name_w)];
            out.extend(cols.iter().skip(1).map(|c| (*c, fixed_width(*c, date_w))));
            return out;
        }
        cols.pop();
    }
}

fn cell_text(
    entry: &PanelEntry,
    column: Column,
    width: u16,
    computed: Option<u64>,
    date: &DateFormat,
    git: Option<GitMark>,
) -> String {
    let w = usize::from(width);
    match column {
        Column::Git => {
            let code: String = git.map_or_else(String::new, |m| m.code().iter().collect());
            text::pad_right(&code, w)
        }
        Column::Name => text::pad_right(&text::sanitize(&entry.name), w),
        Column::Size => text::pad_left(&sized_text(entry, computed), w),
        Column::Modified => text::pad_right(&date.format(entry.modified), w),
        Column::Permissions => {
            let perms = if entry.is_parent {
                String::new()
            } else {
                format_mode(entry.mode, &entry.kind)
            };
            text::pad_right(&perms, w)
        }
    }
}

struct RowStyle<'a> {
    app: &'a App,
    styles: &'a Styles,
    highlight: &'a Highlighter,
    date: &'a DateFormat,
    panel: &'a PanelState,
    active: bool,
    now: Instant,
    git: Option<&'a DirStatus>,
}

impl RowStyle<'_> {
    /// The git mark of `entry`, if any.
    fn git_mark(&self, entry: &PanelEntry) -> Option<GitMark> {
        if entry.is_parent {
            return None;
        }
        self.git.and_then(|g| g.mark(&entry.file_name))
    }

    /// The style of `entry`'s git mark on a row drawn with `row`.
    fn git_style(&self, index: usize, mark: Option<GitMark>, row: Style) -> Style {
        let on_cursor = self.active && index == self.panel.cursor();
        match mark.and_then(|m| m.kind()) {
            Some(kind) if !on_cursor => self.styles.git(row, kind),
            _ => row,
        }
    }

    fn of(&self, index: usize, entry: &PanelEntry) -> Style {
        let s = self.styles;
        let mut style = if entry.is_dir() {
            s.directory()
        } else {
            s.panel()
        };
        if !entry.is_parent {
            style = self.highlight.apply(&entry.file_name, style);
        }
        let selected = self.panel.is_selected(entry);
        if selected {
            style = s.selected(style);
        }
        if self
            .panel
            .is_recently_changed(&entry.file_name, self.now, CHANGE_HIGHLIGHT)
        {
            style = s.changed(style);
        }
        if self.active && index == self.panel.cursor() {
            style = if selected {
                s.cursor().add_modifier(Modifier::BOLD)
            } else {
                s.cursor()
            };
        }
        style
    }
}

/// Draws panel `i` of `app` into `rect`. Returns where the terminal cursor
/// goes when the quick-search box is open on this panel.
pub fn render(frame_: &mut Frame, app: &App, i: usize, rect: Rect) -> Option<Position> {
    let styles = app.styles();
    let panel = app.panel(i);
    let active = app.active() == i;
    let buf = frame_.buffer_mut();
    fill(buf, rect, styles.panel());
    let mut title = panel
        .list_title()
        .map_or_else(|| panel.location().to_string(), str::to_owned);
    if let Some(mask) = panel.filter() {
        title = format!("[{}] {title}", mask.as_str());
    }
    let git = app.git_status(i);
    if let Some(status) = git {
        title = format!("{title} ({})", status.branch.label());
    }
    frame(
        buf,
        rect,
        &title,
        styles.border(active),
        styles.title(active),
    );
    let layout = panel_layout(rect);
    let rows = RowStyle {
        app,
        styles,
        highlight: app.highlighter(),
        date: app.date_format(),
        panel,
        active,
        now: app.now(),
        git,
    };
    let sep_style = styles.border(false);
    if panel.view_mode == ViewMode::Brief {
        render_brief(buf, &rows, layout.header, layout.list, sep_style);
    } else {
        render_columns(buf, &rows, layout.header, layout.list, sep_style);
    }
    if let Some(sep) = layout.separator {
        separator(buf, sep, styles.border(active));
    }
    if let Some(info) = layout.info {
        render_info(buf, app, i, info);
    }
    match app.quick_search() {
        Some(query) if active => quick_search_box(buf, styles, rect, query),
        _ => None,
    }
}

fn render_columns(
    buf: &mut Buffer,
    rows: &RowStyle<'_>,
    header: Option<Rect>,
    list: Rect,
    sep_style: Style,
) {
    let cols = fit_columns(
        rows.panel.view_mode,
        list.width,
        rows.date.width(),
        rows.git.is_some(),
    );
    let draw_row = |buf: &mut Buffer, y: u16, cells: Vec<(String, Style)>, sep: Style| {
        let mut x = list.x;
        for (k, (cell, style)) in cells.iter().enumerate() {
            if k > 0 {
                put(buf, x, y, "│", 1, sep);
                x = x.saturating_add(1);
            }
            let w = cols[k].1;
            put(buf, x, y, cell, w, *style);
            x = x.saturating_add(w);
        }
    };
    if let Some(h) = header {
        let style = rows.styles.header();
        let cells = cols
            .iter()
            .map(|(c, w)| (text::center(header_name(*c), usize::from(*w)), style))
            .collect();
        draw_row(buf, h.y, cells, sep_style);
    }
    let panel = rows.panel;
    for r in 0..list.height {
        let index = panel.scroll_offset + usize::from(r);
        let Some(entry) = panel.entry(index) else {
            let style = rows.styles.panel();
            let blanks = cols
                .iter()
                .map(|(_, w)| (" ".repeat(usize::from(*w)), style))
                .collect();
            draw_row(buf, list.y + r, blanks, sep_style);
            continue;
        };
        let style = rows.of(index, entry);
        let computed = rows.app.dir_size(entry).map(|s| s.bytes);
        let mark = rows.git_mark(entry);
        let cells = cols
            .iter()
            .map(|(c, w)| {
                let cell_style = match c {
                    Column::Size if computed.is_some() => computed_size_style(style),
                    Column::Git => rows.git_style(index, mark, style),
                    _ => style,
                };
                (
                    cell_text(entry, *c, *w, computed, rows.date, mark),
                    cell_style,
                )
            })
            .collect();
        let on_cursor = rows.active && index == panel.cursor();
        let sep = if on_cursor { style } else { sep_style };
        draw_row(buf, list.y + r, cells, sep);
    }
}

fn render_brief(
    buf: &mut Buffer,
    rows: &RowStyle<'_>,
    header: Option<Rect>,
    list: Rect,
    sep_style: Style,
) {
    let columns = brief_columns(list);
    let panel = rows.panel;
    let height = usize::from(list.height);
    for (c, &(x, w)) in columns.iter().enumerate() {
        let last = c + 1 == columns.len();
        let sep_x = x.saturating_add(w);
        if let Some(h) = header {
            put(
                buf,
                x,
                h.y,
                &text::center("Name", usize::from(w)),
                w,
                rows.styles.header(),
            );
            if !last {
                put(buf, sep_x, h.y, "│", 1, sep_style);
            }
        }
        for r in 0..list.height {
            let y = list.y + r;
            if !last {
                put(buf, sep_x, y, "│", 1, sep_style);
            }
            let index = panel.scroll_offset + c * height + usize::from(r);
            if let Some(entry) = panel.entry(index) {
                let style = rows.of(index, entry);
                let mark = rows.git_mark(entry);
                let brief = mark.and_then(|m| m.brief()).filter(|_| w >= 3);
                let name_w = usize::from(w) - usize::from(brief.is_some());
                let name = text::pad_right(&text::sanitize(&entry.name), name_w);
                put(buf, x, y, &name, w, style);
                if let Some(c) = brief {
                    let at = x.saturating_add(w - 1);
                    put(
                        buf,
                        at,
                        y,
                        &c.to_string(),
                        1,
                        rows.git_style(index, mark, style),
                    );
                }
            }
        }
    }
}

/// A computed folder size stands out from file sizes: italic, on top of
/// the row's own style.
fn computed_size_style(row: Style) -> Style {
    row.add_modifier(Modifier::ITALIC)
}

fn render_info(buf: &mut Buffer, app: &App, i: usize, info: Rect) {
    let (styles, panel) = (app.styles(), app.panel(i));
    let w = usize::from(info.width);
    let computing = if app.sizes_computing() {
        "  computing…"
    } else {
        ""
    };
    let line = if panel.selected_count() > 0 {
        let summary = format!(
            "{} selected, {}{computing}",
            panel.selected_count(),
            format_size(app.selected_bytes(i))
        );
        text::center(&summary, w)
    } else if let Some(entry) = panel.cursor_entry() {
        let right = if entry.is_parent {
            computing.trim_start().to_owned()
        } else {
            let computed = app.dir_size(entry).map(|s| s.bytes);
            format!(
                "{computing} {} {}",
                sized_text(entry, computed),
                app.date_format().format(entry.modified)
            )
        };
        let right_w = text::width(&right).min(w);
        let name = text::pad_right(&text::sanitize(&entry.name), w - right_w);
        format!("{name}{}", text::truncate_end(&right, right_w))
    } else {
        String::new()
    };
    put(buf, info.x, info.y, &line, info.width, styles.panel());
}

fn quick_search_box(
    buf: &mut Buffer,
    styles: &Styles,
    rect: Rect,
    query: &str,
) -> Option<Position> {
    if rect.width < 6 || rect.height < 2 {
        return None;
    }
    let y = rect.bottom() - 1;
    let x = rect.x + 1;
    let max = usize::from(rect.width - 2);
    let label = "Search: ";
    let (shown, col) = text::input_window(query, query.len(), max.saturating_sub(label.len() + 1));
    let line = text::pad_right(&format!("{label}{shown}"), max);
    put(buf, x, y, &line, rect.width - 2, styles.focus());
    Some(Position::new(x + (label.len() + col) as u16, y))
}
