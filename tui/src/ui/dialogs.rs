//! Dialog rendering. Every dialog is a framed box centred on the screen,
//! sized to its content and clipped to the screen; when the screen is too
//! small the content scrolls so the focused line stays visible.

use super::draw::{button_rows, fill, frame, lines_in};
use super::panel::format_time;
use crate::app::dialog::{
    CONFLICT_BUTTONS, Confirm, ConflictPrompt, Control, Dialog, ERROR_BUTTONS, ErrorPrompt, Form,
    Menu, Message,
};
use crate::app::secret::SecretPrompt;
use crate::layout::centered;
use crate::style::Styles;
use crate::text;
use farm_core::view::format_size;
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};

/// Preferred inner width of dialogs.
const DIALOG_W: u16 = 64;

/// Lines of a dialog body plus where the input cursor goes.
struct Body {
    title: String,
    lines: Vec<Line<'static>>,
    focus: usize,
    /// Line index and column of the text cursor, for forms.
    cursor: Option<(usize, u16)>,
    width: u16,
    danger: bool,
}

/// Draws `dialog` over `area`. Returns the text cursor position, if any.
pub fn render(
    frame_: &mut Frame,
    dialog: &Dialog,
    styles: &Styles,
    area: Rect,
) -> Option<Position> {
    let inner_max = area.width.saturating_sub(4).max(1);
    let body = match dialog {
        Dialog::Form(f) => form(f, styles, inner_max),
        Dialog::Confirm(c) => confirm(c, styles, inner_max),
        Dialog::Conflict(p) => conflict(p, styles, inner_max),
        Dialog::JobError(p) => job_error(p, styles, inner_max),
        Dialog::Menu(m) => menu(m, styles, inner_max),
        Dialog::Message(m) => message(m, styles, inner_max),
        Dialog::Secret(s) => secret(s, styles, inner_max),
    };
    let rect = centered(area, body.width + 4, body.lines.len() as u16 + 2);
    let buf = frame_.buffer_mut();
    fill(buf, rect, styles.dialog());
    let border = if body.danger {
        styles.error()
    } else {
        styles.dialog_border()
    };
    frame(buf, rect, &body.title, border, border);
    let inner = Rect::new(
        rect.x.saturating_add(2),
        rect.y.saturating_add(1),
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let rows = lines_in(buf, inner, &body.lines, body.focus);
    let (line, col) = body.cursor?;
    let y = (*rows.get(line)?)?;
    (col < inner.width).then(|| Position::new(inner.x + col, y))
}

fn plain(s: impl Into<String>, styles: &Styles) -> Line<'static> {
    Line::from(Span::styled(s.into(), styles.dialog()))
}

/// Width for content lines `widths` within `max` cells.
fn fit(widths: impl Iterator<Item = usize>, max: u16) -> u16 {
    let want = widths.max().unwrap_or(0).max(usize::from(DIALOG_W) / 2);
    (want.min(usize::from(max))) as u16
}

fn form(f: &Form, styles: &Styles, max: u16) -> Body {
    let width = DIALOG_W.min(max);
    let w = usize::from(width);
    let mut lines = Vec::new();
    let mut focus = 0;
    let mut cursor = None;
    for (i, control) in f.controls.iter().enumerate() {
        let focused = i == f.focus;
        match control {
            Control::Label(label) => lines.push(plain(text::truncate_end(label, w), styles)),
            Control::Text { label, line } => {
                lines.push(plain(text::truncate_end(label, w), styles));
                let (shown, col) = text::input_window(line.text(), line.cursor(), w);
                if focused {
                    focus = lines.len();
                    cursor = Some((lines.len(), col as u16));
                }
                lines.push(Line::from(Span::styled(
                    text::pad_right(&shown, w),
                    styles.input(),
                )));
            }
            Control::Check { label, checked } => {
                let mark = if *checked { "[x] " } else { "[ ] " };
                let style = if focused {
                    styles.focus()
                } else {
                    styles.dialog()
                };
                if focused {
                    focus = lines.len();
                }
                lines.push(Line::from(Span::styled(
                    text::truncate_end(&format!("{mark}{label}"), w),
                    style,
                )));
            }
            Control::Choice {
                label,
                options,
                index,
            } => {
                let value = options.get(*index).copied().unwrap_or("");
                let style = if focused {
                    styles.focus()
                } else {
                    styles.dialog()
                };
                if focused {
                    focus = lines.len();
                }
                lines.push(Line::from(vec![
                    Span::styled(format!("{label} "), styles.dialog()),
                    Span::styled(format!("< {value} >"), style),
                ]));
            }
        }
    }
    lines.push(plain(
        text::truncate_end("Enter OK · Esc Cancel · Tab next field · Space change", w),
        styles,
    ));
    Body {
        title: f.title.clone(),
        lines,
        focus,
        cursor,
        width,
        danger: false,
    }
}

fn with_buttons(
    title: String,
    mut lines: Vec<Line<'static>>,
    buttons: &[(&str, Option<char>)],
    focus: usize,
    width: u16,
    styles: &Styles,
    danger: bool,
) -> Body {
    lines.push(plain("", styles));
    let (rows, focus_row) = button_rows(buttons, focus, width, styles);
    let focus = lines.len() + focus_row;
    lines.extend(rows);
    Body {
        title,
        lines,
        focus,
        cursor: None,
        width,
        danger,
    }
}

fn confirm(c: &Confirm, styles: &Styles, max: u16) -> Body {
    let width = fit(c.lines.iter().map(|l| text::width(l)), max);
    let lines = c
        .lines
        .iter()
        .map(|l| plain(text::center(l, usize::from(width)), styles))
        .collect();
    let buttons: Vec<_> = c.buttons.iter().map(|b| (b.as_str(), None)).collect();
    with_buttons(
        c.title.clone(),
        lines,
        &buttons,
        c.focus,
        width,
        styles,
        c.danger,
    )
}

fn conflict(p: &ConflictPrompt, styles: &Styles, max: u16) -> Body {
    let width = DIALOG_W.min(max);
    let w = usize::from(width);
    let row = |what: &str, size: u64, time| {
        format!("{what:<10}{:>8}  {}", format_size(size), format_time(time))
    };
    let mark = if p.apply_all { "[x]" } else { "[ ]" };
    let lines = vec![
        plain("The destination already exists:", styles),
        plain(
            text::truncate_start(&p.dest.display().to_string(), w),
            styles,
        ),
        plain(row("New", p.src_size, p.src_modified), styles),
        plain(row("Existing", p.dest_size, p.dest_modified), styles),
        plain(format!("{mark} Apply to all (A)"), styles),
    ];
    let buttons: Vec<_> = CONFLICT_BUTTONS.iter().map(|b| (b.0, Some(b.1))).collect();
    with_buttons(
        "File exists".into(),
        lines,
        &buttons,
        p.focus,
        width,
        styles,
        false,
    )
}

fn job_error(p: &ErrorPrompt, styles: &Styles, max: u16) -> Body {
    let width = DIALOG_W.min(max);
    let w = usize::from(width);
    let mut lines = vec![plain(
        text::truncate_start(&p.path.display().to_string(), w),
        styles,
    )];
    lines.extend(
        text::wrap(&p.message, w)
            .into_iter()
            .map(|l| plain(l, styles)),
    );
    let buttons: Vec<_> = ERROR_BUTTONS.iter().map(|b| (b.0, Some(b.1))).collect();
    with_buttons(
        "Error".into(),
        lines,
        &buttons,
        p.focus,
        width,
        styles,
        true,
    )
}

fn menu(m: &Menu, styles: &Styles, max: u16) -> Body {
    let widths = m
        .items
        .iter()
        .map(|(l, h)| text::width(l) + text::width(h) + 3);
    let width = fit(widths, max);
    let w = usize::from(width);
    let mut lines: Vec<Line<'static>> = m
        .items
        .iter()
        .enumerate()
        .map(|(i, (label, hint))| {
            let hint_w = text::width(hint).min(w / 2);
            let left = text::pad_right(label, w.saturating_sub(hint_w + 1));
            let style = if i == m.cursor {
                styles.focus()
            } else {
                styles.dialog()
            };
            Line::from(Span::styled(
                format!("{left} {}", text::pad_left(hint, hint_w)),
                style,
            ))
        })
        .collect();
    if lines.is_empty() {
        lines.push(plain("(empty)", styles));
    }
    Body {
        title: m.title.clone(),
        lines,
        focus: m.cursor,
        cursor: None,
        width,
        danger: false,
    }
}

fn message(m: &Message, styles: &Styles, max: u16) -> Body {
    let width = fit(m.lines.iter().map(|l| text::width(l)), max);
    let lines = m
        .lines
        .iter()
        .flat_map(|l| text::wrap(l, usize::from(width)))
        .map(|l| plain(l, styles))
        .collect();
    with_buttons(
        m.title.clone(),
        lines,
        &[("OK", None)],
        0,
        width,
        styles,
        m.error,
    )
}

/// A masked input: one `•` per typed character, or the text itself when
/// the prompt allows echo.
fn secret(s: &SecretPrompt, styles: &Styles, max: u16) -> Body {
    let width = DIALOG_W.min(max);
    let w = usize::from(width);
    let mut lines: Vec<Line<'static>> = s
        .lines
        .iter()
        .flat_map(|l| text::wrap(l, w))
        .map(|l| plain(l, styles))
        .collect();
    let typed = match s.shown() {
        Some(text) => text.to_owned(),
        None => "•".repeat(s.len()),
    };
    let (shown, col) = text::input_window(&typed, typed.len(), w);
    let focus = lines.len();
    lines.push(Line::from(Span::styled(
        text::pad_right(&shown, w),
        styles.input(),
    )));
    lines.push(plain(
        text::truncate_end("Enter OK · Esc Cancel · not stored or logged", w),
        styles,
    ));
    Body {
        title: s.title.clone(),
        lines,
        focus,
        cursor: Some((focus, col as u16)),
        width,
        danger: false,
    }
}
