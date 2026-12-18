//! Rendering of the whole screen from an [`App`].

mod bars;
mod dialogs;
mod draw;
mod editor;
mod nav;
mod panel;
mod preview;
mod screens;
mod tools;
mod tree;
mod viewer;

pub use panel::{format_time, size_text};
pub use screens::progress_bar;

use crate::app::{App, Screen};
use crate::layout::main_layout;
use ratatui::Frame;

/// Draws everything: the current screen, then the open dialog on top.
pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let styles = *app.styles();
    app.sync_scroll();
    draw::fill(frame.buffer_mut(), area, styles.screen());
    let mut cursor = None;
    let graphics = app.dialog().is_none();
    let color = app.color_mode();
    match app.screen_mut() {
        Screen::Panels => cursor = render_panels(frame, app),
        Screen::Viewer(v) => viewer::render(frame.buffer_mut(), v, &styles, area),
        Screen::Help { scroll } => {
            let scroll = *scroll;
            let lines = app.help_lines();
            screens::help(frame.buffer_mut(), &styles, area, &lines, scroll);
        }
        Screen::Find(f) => screens::find(frame.buffer_mut(), &styles, area, f),
        Screen::Image(i) => {
            preview::image_screen(frame.buffer_mut(), &styles, area, i, color, graphics);
        }
        Screen::Editor(e) => cursor = editor::render(frame.buffer_mut(), e, &styles, area),
        Screen::Jobs { cursor: job } => {
            let job = *job;
            let undo = crate::app::undo::history_lines(app.undo_journal());
            screens::jobs(frame.buffer_mut(), &styles, area, app.tracker(), job, &undo);
        }
    }
    if let Some(tool) = app.tool() {
        cursor = tools::render(frame.buffer_mut(), tool, &styles, area);
    }
    if let Some(dialog) = app.dialog() {
        cursor = dialogs::render(frame, dialog, &styles, area);
    }
    if let Some(pos) = cursor {
        frame.set_cursor_position(pos);
    }
}

fn render_panels(frame: &mut Frame, app: &mut App) -> Option<ratatui::layout::Position> {
    let area = frame.area();
    let layout = main_layout(area, app.active(), app.inactive_hidden(), app.fullscreen());
    let mut cursor = None;
    for (i, rect) in layout.panels.iter().enumerate() {
        let Some(rect) = *rect else { continue };
        let active = i == app.active();
        let styles = *app.styles();
        if let Some(screen) = app.tree_view_mut().filter(|t| t.panel() == i) {
            if let Some(pos) = tree::render(frame.buffer_mut(), &styles, rect, screen, active) {
                cursor = Some(pos);
            }
        } else if !active && app.quick_view().is_some() {
            let target = app.quick_view_target();
            let graphics =
                app.dialog().is_none() && app.tool().is_none() && app.overlay().is_none();
            if let Some(qv) = app.quick_view_mut() {
                preview::quick_view(frame.buffer_mut(), &styles, rect, qv, target, graphics);
            }
        } else if let Some(pos) = panel::render(frame, app, i, rect) {
            cursor = Some(pos);
        }
    }
    let buf = frame.buffer_mut();
    bars::status(buf, app, layout.status);
    let command_cursor = bars::command_line(buf, app, layout.command);
    let labels = app.keymap().fkey_labels();
    bars::keybar(buf, app.styles(), layout.keybar, &labels);
    let styles = *app.styles();
    if let Some((overlay, bookmarks)) = app.overlay_with_bookmarks() {
        return nav::render(buf, &styles, area, overlay, bookmarks);
    }
    cursor.or(command_cursor)
}
