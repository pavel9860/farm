//! The multi-rename dialog: rule fields on top, the old → new preview
//! below, a status line and the keys at the bottom.

use super::{control, full, line_at};
use crate::app::tools::rename::RenameDialog;
use crate::style::Styles;
use crate::text;
use farm_core::rename::ProblemKind;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

/// Rows of rule controls (indices into the form) on wide screens.
const WIDE_ROWS: [&[usize]; 4] = [&[0], &[1, 2], &[3, 4, 5], &[6, 7]];
/// Below this inner width, one control per row.
const WIDE_MIN: u16 = 60;

pub fn render(buf: &mut Buffer, d: &RenameDialog, styles: &Styles, area: Rect) -> Option<Position> {
    let plan = d.plan();
    let title = match d.fields() {
        Some(_) => format!("Multi-rename: {} item(s)", plan.items.len()),
        None => format!("Rename in editor: {} item(s)", plan.items.len()),
    };
    let inner = full(buf, styles, area, &title);
    if inner.width == 0 || inner.height == 0 {
        return None;
    }
    let footer = inner.height.min(2);
    let body = inner.height - footer;
    let mut cursor = None;
    let mut used = 0u16;
    if let Some(form) = d.fields() {
        let narrow: Vec<Vec<usize>> = (0..form.controls.len()).map(|i| vec![i]).collect();
        let rows: Vec<&[usize]> = if inner.width >= WIDE_MIN {
            WIDE_ROWS.to_vec()
        } else {
            narrow.iter().map(Vec::as_slice).collect()
        };
        for row in rows {
            if used >= body {
                break;
            }
            let cell = inner.width / row.len() as u16;
            for (k, &i) in row.iter().enumerate() {
                let x = inner.x + cell * k as u16;
                let width = cell.saturating_sub(if k + 1 < row.len() { 1 } else { 0 });
                let at = Position::new(x, inner.y + used);
                if let Some(pos) = control(buf, styles, form, i, at, width) {
                    cursor = Some(pos);
                }
            }
            used += 1;
        }
    }
    let list = Rect::new(inner.x, inner.y + used, inner.width, body - used);
    preview(buf, d, styles, list);
    let status = Rect::new(inner.x, inner.y + body, inner.width, footer);
    let (message, style) = status_line(d, styles);
    line_at(buf, status, 0, &message, style);
    let keys = "Enter Rename · Esc Cancel · Tab Next field · PgUp/PgDn Scroll";
    line_at(buf, status, 1, keys, styles.dim());
    cursor
}

fn status_line(d: &RenameDialog, styles: &Styles) -> (String, ratatui::style::Style) {
    let plan = d.plan();
    if d.is_applying() {
        return ("Renaming…".into(), styles.dialog());
    }
    if let Some(err) = d.rule_error() {
        return (err.to_owned(), styles.error());
    }
    if let Some(notice) = d.notice() {
        return (notice.to_owned(), styles.error());
    }
    let changes = plan.changes().count();
    let first = plan.problems.iter().find(|p| p.kind.is_blocking());
    match first {
        Some(p) => {
            let at = p
                .index
                .map_or_else(String::new, |i| format!("item {}: ", i + 1));
            let more = plan.blocking_count();
            (
                format!("{more} problem(s) · {at}{}", p.kind.describe()),
                styles.error(),
            )
        }
        None => (
            format!("{changes} item(s) will be renamed"),
            styles.dialog(),
        ),
    }
}

fn preview(buf: &mut Buffer, d: &RenameDialog, styles: &Styles, list: Rect) {
    if list.height == 0 {
        return;
    }
    let w = usize::from(list.width);
    let old_w = w.saturating_sub(3) / 2;
    let new_w = w.saturating_sub(old_w + 3);
    let header = format!("{} → {}", text::pad_right("Old name", old_w), "New name");
    line_at(buf, list, 0, &header, styles.header());
    let rows = usize::from(list.height - 1);
    let plan = d.plan();
    let start = d.scroll.min(plan.items.len().saturating_sub(rows));
    for (k, (index, (from, new))) in plan
        .items
        .iter()
        .enumerate()
        .skip(start)
        .take(rows)
        .enumerate()
    {
        let old = from
            .file_name()
            .unwrap_or(from.as_os_str())
            .to_string_lossy();
        let new = new.to_string_lossy();
        let problem = plan.problem_of(index);
        let (shown, style) = match problem {
            Some(ProblemKind::Unchanged) => ("(unchanged)".to_owned(), styles.dim()),
            Some(ProblemKind::NotUnicode) => ("(skipped: not Unicode)".to_owned(), styles.dim()),
            Some(kind) => (format!("{new}  ! {}", kind.describe()), styles.error()),
            None => (new.into_owned(), styles.dialog()),
        };
        let row = format!(
            "{} → {}",
            text::pad_right(&old, old_w),
            text::truncate_end(&shown, new_w)
        );
        line_at(buf, list, k as u16 + 1, &row, style);
    }
}
