//! List-shaped tool screens: the sync preview, checksum results and
//! checksum verification.

use super::{busy, full, line_at};
use crate::app::tools::checkpoints::ChangesDialog;
use crate::app::tools::checksum::{ChecksumPhase, ChecksumTool, VerifyPhase, VerifyTool};
use crate::app::tools::compare::SyncDialog;
use crate::style::Styles;
use crate::text;
use crate::ui::progress_bar;
use farm_core::checkpoint::ChangeKind;
use farm_core::checksum::VerifyStatus;
use farm_core::compare::Status;
use farm_core::compare::sync::SyncAction;
use farm_core::view::format_size;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Draws `rows` in `list` scrolled to keep `cursor` visible; the cursor
/// row is highlighted. Each row comes with its own style.
fn rows(buf: &mut Buffer, styles: &Styles, list: Rect, items: &[(String, Style)], cursor: usize) {
    let height = usize::from(list.height);
    if height == 0 {
        return;
    }
    let start = (cursor + 1)
        .saturating_sub(height)
        .min(items.len().saturating_sub(height));
    for (k, (row, style)) in items.iter().enumerate().skip(start).take(height) {
        let style = if k == cursor { styles.focus() } else { *style };
        line_at(buf, list, (k - start) as u16, row, style);
    }
}

/// Splits a full-screen tool's inside into list and two footer lines.
fn split(inner: Rect) -> (Rect, Rect) {
    let footer = inner.height.min(2);
    let list = Rect::new(inner.x, inner.y, inner.width, inner.height - footer);
    let foot = Rect::new(inner.x, inner.y + list.height, inner.width, footer);
    (list, foot)
}

fn action_label(action: Option<SyncAction>) -> &'static str {
    match action {
        Some(SyncAction::CopyToRight) => "copy  →   ",
        Some(SyncAction::CopyToLeft) => "  ←  copy ",
        Some(SyncAction::TrashLeft) => "trash left",
        Some(SyncAction::TrashRight) => "trash right",
        None => "skip      ",
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::LeftOnly => "only left  ",
        Status::RightOnly => "only right ",
        Status::LeftNewer => "newer left ",
        Status::RightNewer => "newer right",
        Status::Different => "different  ",
        Status::Same => "same       ",
    }
}

pub fn sync(buf: &mut Buffer, d: &SyncDialog, styles: &Styles, area: Rect) {
    let title = format!("Synchronize {} ⇄ {}", d.left.display(), d.right.display());
    let inner = full(buf, styles, area, &title);
    let (list, foot) = split(inner);
    let items: Vec<(String, Style)> = d
        .items
        .iter()
        .map(|item| {
            let slash = if item.is_dir { "/" } else { "" };
            let row = format!(
                "{} {} {}{slash}",
                text::pad_right(action_label(item.action), 11),
                status_label(item.status),
                item.rel.display()
            );
            let style = if item.action.is_none() {
                styles.dim()
            } else {
                styles.dialog()
            };
            (row, style)
        })
        .collect();
    rows(buf, styles, list, &items, d.cursor);
    let count = |a: SyncAction| d.items.iter().filter(|i| i.action == Some(a)).count();
    let summary = format!(
        "{} to the right · {} to the left · {} to trash",
        count(SyncAction::CopyToRight),
        count(SyncAction::CopyToLeft),
        count(SyncAction::TrashLeft) + count(SyncAction::TrashRight)
    );
    line_at(buf, foot, 0, &summary, styles.dialog());
    let keys = "Space Change action · Enter Start · Esc Cancel";
    line_at(buf, foot, 1, keys, styles.dim());
}

pub fn changes(buf: &mut Buffer, d: &ChangesDialog, styles: &Styles, area: Rect) {
    let title = format!(
        "Changes since {} in {}",
        d.taken(),
        d.checkpoint.root.display()
    );
    let inner = full(buf, styles, area, &title);
    let (list, foot) = split(inner);
    let items: Vec<(String, Style)> = d
        .items
        .iter()
        .enumerate()
        .map(|(i, change)| {
            let (mark, what) = match change.kind {
                ChangeKind::Added => ('+', "added   "),
                ChangeKind::Modified => ('~', "modified"),
                ChangeKind::Deleted => ('-', "deleted "),
            };
            let picked = if d.marked.contains(&i) { '*' } else { ' ' };
            let slash = if change.is_dir { "/" } else { "" };
            let row = format!("{picked}{mark} {what} {}{slash}", change.rel.display());
            let style = if d.marked.contains(&i) {
                styles.dialog_border()
            } else {
                styles.dialog()
            };
            (row, style)
        })
        .collect();
    rows(buf, styles, list, &items, d.cursor);
    let count = |k: ChangeKind| d.items.iter().filter(|c| c.kind == k).count();
    let summary = format!(
        "{} added · {} modified · {} deleted · {} marked",
        count(ChangeKind::Added),
        count(ChangeKind::Modified),
        count(ChangeKind::Deleted),
        d.marked.len()
    );
    line_at(buf, foot, 0, &summary, styles.dialog());
    let keys = "Enter Diff · Space Mark · F5 Restore (marked or cursor; newer files go to the trash) · Esc Close";
    line_at(buf, foot, 1, keys, styles.dim());
}

pub fn checksum(buf: &mut Buffer, t: &ChecksumTool, styles: &Styles, area: Rect) {
    let name = t.algorithm.name();
    match &t.phase {
        ChecksumPhase::Running { progress, .. } => {
            let pct = (progress.bytes.saturating_mul(100))
                .checked_div(t.total)
                .map(|p| p.min(100) as u8);
            let first = format!("File {} of {}", (progress.file + 1).min(t.files), t.files);
            let second = format!(
                "{} {} / {}",
                progress_bar(pct, 22),
                format_size(progress.bytes),
                format_size(t.total)
            );
            busy(buf, styles, area, name, &[&first, &second, "Esc cancels"]);
        }
        ChecksumPhase::Done { results, cursor } => {
            let title = format!("{name}: {} file(s)", results.len());
            let inner = full(buf, styles, area, &title);
            let (list, foot) = split(inner);
            let items: Vec<(String, Style)> = results
                .iter()
                .map(|(file, hex)| {
                    let file = file.to_string_lossy();
                    match hex {
                        Ok(hex) => (format!("{hex}  {file}"), styles.dialog()),
                        Err(err) => (format!("{file}: {err}"), styles.error()),
                    }
                })
                .collect();
            rows(buf, styles, list, &items, *cursor);
            let note = if t.skipped_dirs > 0 {
                format!("{} folder(s) skipped", t.skipped_dirs)
            } else {
                String::new()
            };
            line_at(buf, foot, 0, &note, styles.dialog());
            let keys = "Enter Hash to command line · F2 Save · Esc Close";
            line_at(buf, foot, 1, keys, styles.dim());
        }
    }
}

pub fn verify(buf: &mut Buffer, t: &VerifyTool, styles: &Styles, area: Rect) {
    let file = t.file.to_string_lossy();
    match &t.phase {
        VerifyPhase::Running { bytes, .. } => {
            let read = format!("{} read", format_size(*bytes));
            busy(
                buf,
                styles,
                area,
                &format!("Verifying {file}"),
                &[&read, "Esc cancels"],
            );
        }
        VerifyPhase::Done {
            lines,
            malformed,
            cursor,
        } => {
            let title = format!("{} check of {file}", t.algorithm.name());
            let inner = full(buf, styles, area, &title);
            let (list, foot) = split(inner);
            let items: Vec<(String, Style)> = lines
                .iter()
                .map(|(line, status)| {
                    let name = line.name.to_string_lossy();
                    match status {
                        VerifyStatus::Ok => (format!("OK       {name}"), styles.dialog()),
                        VerifyStatus::Failed => (format!("FAILED   {name}"), styles.error()),
                        VerifyStatus::Missing => (format!("MISSING  {name}"), styles.error()),
                        VerifyStatus::Error(e) => (format!("ERROR    {name}: {e}"), styles.error()),
                    }
                })
                .collect();
            rows(buf, styles, list, &items, *cursor);
            let count = |f: fn(&VerifyStatus) -> bool| lines.iter().filter(|l| f(&l.1)).count();
            let mut summary = format!(
                "{} OK · {} failed · {} missing",
                count(|s| *s == VerifyStatus::Ok),
                count(|s| matches!(s, VerifyStatus::Failed | VerifyStatus::Error(_))),
                count(|s| *s == VerifyStatus::Missing)
            );
            if *malformed > 0 {
                summary.push_str(&format!(" · {malformed} unreadable line(s)"));
            }
            line_at(buf, foot, 0, &summary, styles.dialog());
            line_at(buf, foot, 1, "Esc Close", styles.dim());
        }
    }
}
