//! Screen geometry shared by rendering, paging and mouse hit-testing.
//!
//! All arithmetic saturates, so any terminal size (including 0x0) yields
//! valid, possibly empty, rectangles.

use farm_core::view::ViewMode;
use ratatui::layout::Rect;

/// Below this width the panels are stacked vertically.
pub const STACK_BELOW_COLUMNS: u16 = 80;

/// Number of name columns in Brief mode.
pub const BRIEF_COLUMNS: u16 = 3;

/// The regions of the main (panels) screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainLayout {
    /// Outer rectangle of each panel; `None` when hidden.
    pub panels: [Option<Rect>; 2],
    /// Job progress / message line.
    pub status: Rect,
    /// Command line.
    pub command: Rect,
    /// Function-key bar.
    pub keybar: Rect,
}

/// Splits `area` into panels, status line, command line and key bar.
/// With `hide_inactive`, the active panel takes the whole panel area.
pub fn main_layout(area: Rect, active: usize, hide_inactive: bool, fullscreen: bool) -> MainLayout {
    let row = |offset_from_bottom: u16| {
        let y = area.bottom().checked_sub(offset_from_bottom);
        match y {
            Some(y) if y >= area.y => Rect::new(area.x, y, area.width, 1),
            _ => Rect::new(area.x, area.y, area.width, 0),
        }
    };
    // No function-key bar: the status and command rows sit at the bottom.
    // Fullscreen gives the active panel the whole screen.
    let empty = Rect::new(area.x, area.bottom(), area.width, 0);
    let keybar = empty;
    let (command, status) = if fullscreen {
        (empty, empty)
    } else {
        (row(1), row(2))
    };
    let rows = if fullscreen { 0 } else { 2 };
    let hide_inactive = hide_inactive || fullscreen;
    let panels_area = Rect::new(area.x, area.y, area.width, area.height.saturating_sub(rows));
    let mut panels = [None, None];
    if hide_inactive {
        panels[active.min(1)] = Some(panels_area);
    } else if area.width < STACK_BELOW_COLUMNS {
        let top = panels_area.height / 2;
        panels[0] = Some(Rect::new(
            panels_area.x,
            panels_area.y,
            panels_area.width,
            top,
        ));
        panels[1] = Some(Rect::new(
            panels_area.x,
            panels_area.y + top,
            panels_area.width,
            panels_area.height - top,
        ));
    } else {
        let left = panels_area.width / 2;
        panels[0] = Some(Rect::new(
            panels_area.x,
            panels_area.y,
            left,
            panels_area.height,
        ));
        panels[1] = Some(Rect::new(
            panels_area.x + left,
            panels_area.y,
            panels_area.width - left,
            panels_area.height,
        ));
    }
    MainLayout {
        panels,
        status,
        command,
        keybar,
    }
}

/// The inner regions of one framed panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelLayout {
    /// Column header row, when there is room.
    pub header: Option<Rect>,
    /// File list rows.
    pub list: Rect,
    /// Row of the separator above the info line, when there is room.
    pub separator: Option<Rect>,
    /// Info line, when there is room.
    pub info: Option<Rect>,
}

/// Lays out the inside of a panel framed by a one-cell border. Rows are
/// given up in this order as height shrinks: separator, header, info.
pub fn panel_layout(outer: Rect) -> PanelLayout {
    let inner = Rect::new(
        outer.x.saturating_add(1),
        outer.y.saturating_add(1),
        outer.width.saturating_sub(2),
        outer.height.saturating_sub(2),
    );
    let (has_header, has_info, has_separator) = match inner.height {
        0 | 1 => (false, false, false),
        2 => (false, true, false),
        3 => (true, true, false),
        _ => (true, true, true),
    };
    let mut top = inner.y;
    let mut bottom = inner.bottom();
    let line = |y: u16| Rect::new(inner.x, y, inner.width, 1);
    let header = has_header.then(|| {
        let r = line(top);
        top += 1;
        r
    });
    let info = has_info.then(|| {
        bottom -= 1;
        line(bottom)
    });
    // The separator sits on the frame's column extent so it joins the border.
    let separator = has_separator.then(|| {
        bottom -= 1;
        Rect::new(outer.x, bottom, outer.width, 1)
    });
    PanelLayout {
        header,
        list: Rect::new(inner.x, top, inner.width, bottom.saturating_sub(top)),
        separator,
        info,
    }
}

/// How many entries fit in `list` in view mode `mode`.
pub fn list_capacity(list: Rect, mode: ViewMode) -> usize {
    let rows = usize::from(list.height);
    match mode {
        ViewMode::Brief => rows * usize::from(BRIEF_COLUMNS),
        _ => rows,
    }
}

/// Left edges and widths of the Brief-mode name columns inside `list`,
/// each followed by a one-cell separator except the last.
pub fn brief_columns(list: Rect) -> Vec<(u16, u16)> {
    let n = BRIEF_COLUMNS;
    let usable = list.width.saturating_sub(n - 1);
    let base = usable / n;
    let extra = usable % n;
    let mut x = list.x;
    (0..n)
        .map(|i| {
            let w = base + u16::from(i < extra);
            let col = (x, w);
            x = x.saturating_add(w + 1);
            col
        })
        .collect()
}

/// A rectangle of at most `width` x `height` centred in `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_terminals_stack_panels() {
        let l = main_layout(Rect::new(0, 0, 60, 20), 0, false, false);
        let (a, b) = (l.panels[0].unwrap(), l.panels[1].unwrap());
        assert_eq!(a.width, 60);
        assert_eq!(b.y, a.bottom());
        let wide = main_layout(Rect::new(0, 0, 100, 20), 0, false, false);
        assert_eq!(wide.panels[1].unwrap().x, 50);
    }

    #[test]
    fn zero_sized_area_does_not_underflow() {
        let l = main_layout(Rect::new(0, 0, 0, 0), 1, false, false);
        assert_eq!(l.keybar.height, 0);
        let p = panel_layout(Rect::new(0, 0, 0, 0));
        assert_eq!(p.list.height, 0);
        assert!(brief_columns(Rect::new(0, 0, 1, 1)).len() == 3);
        assert_eq!(
            centered(Rect::new(0, 0, 5, 2), 40, 10),
            Rect::new(0, 0, 5, 2)
        );
    }

    #[test]
    fn panel_rows_are_given_up_as_height_shrinks() {
        let full = panel_layout(Rect::new(0, 0, 40, 10));
        assert!(full.header.is_some() && full.separator.is_some() && full.info.is_some());
        assert_eq!(full.list.height, 5);
        let tiny = panel_layout(Rect::new(0, 0, 40, 4));
        assert!(tiny.header.is_none() && tiny.info.is_some());
        assert_eq!(tiny.list.height, 1);
    }
}
