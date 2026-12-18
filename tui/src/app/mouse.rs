//! Mouse: click to focus and place the cursor, double-click to open,
//! wheel to scroll.

use super::{App, Screen};
use crate::event::Effect;
use crate::layout::{brief_columns, main_layout, panel_layout};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use farm_core::view::ViewMode;
use ratatui::layout::{Position, Rect};
use std::time::{Duration, Instant};

/// Two clicks on the same row within this interval are a double-click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Rows moved per wheel notch.
const WHEEL_STEP: isize = 3;

/// The last left click, for double-click detection.
#[derive(Debug, Clone, Copy)]
pub(super) struct Click {
    at: Instant,
    panel: usize,
    index: usize,
}

impl App {
    pub(super) fn on_mouse(&mut self, ev: MouseEvent, at: Instant, fx: &mut Vec<Effect>) {
        if self.dialog.is_some() || self.nav.overlay.is_some() || self.nav.tree.is_some() {
            return;
        }
        let wheel = match ev.kind {
            MouseEventKind::ScrollUp => -WHEEL_STEP,
            MouseEventKind::ScrollDown => WHEEL_STEP,
            _ => 0,
        };
        match &mut self.screen {
            Screen::Panels => {}
            Screen::Viewer(v) => {
                if wheel != 0 {
                    let _ = v.viewer_mut().scroll_lines(wheel as i64);
                }
                return;
            }
            _ => return,
        }
        let pos = Position::new(ev.column, ev.row);
        let layout = main_layout(
            self.area(),
            self.active,
            self.hide_inactive,
            self.fullscreen,
        );
        let Some((i, rect)) =
            (0..2).find_map(|i| layout.panels[i].filter(|r| r.contains(pos)).map(|r| (i, r)))
        else {
            return;
        };
        if self.quick_view.is_some() && i != self.active {
            return;
        }
        if wheel != 0 {
            self.panels[i].move_cursor(wheel);
            return;
        }
        if ev.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        self.active = i;
        self.quick_search = None;
        let Some(index) = self.hit_index(i, panel_layout(rect).list, pos) else {
            return;
        };
        let double = self.last_click.is_some_and(|c| {
            c.panel == i && c.index == index && at.saturating_duration_since(c.at) <= DOUBLE_CLICK
        });
        self.panels[i].set_cursor(index);
        if double {
            self.last_click = None;
            self.open_cursor(fx);
        } else {
            self.last_click = Some(Click {
                at,
                panel: i,
                index,
            });
        }
    }

    /// The entry index of panel `i` drawn at `pos` inside `list`.
    fn hit_index(&self, i: usize, list: Rect, pos: Position) -> Option<usize> {
        if !list.contains(pos) {
            return None;
        }
        let panel = &self.panels[i];
        let row = usize::from(pos.y - list.y);
        let index = match panel.view_mode {
            ViewMode::Brief => {
                let column = brief_columns(list)
                    .iter()
                    .position(|&(x, w)| pos.x >= x && pos.x < x.saturating_add(w))?;
                panel.scroll_offset + column * usize::from(list.height) + row
            }
            _ => panel.scroll_offset + row,
        };
        (index < panel.len()).then_some(index)
    }
}
