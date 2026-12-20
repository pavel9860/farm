//! How quick view draws images: the terminal's graphics protocol, chosen
//! from its environment, and the cell size in pixels from the tty.
//!
//! Nothing here writes to or reads from the terminal: an in-band query
//! would race the input reader for the answer, and a terminal that never
//! answers would stall. Terminals are recognised by the variables they
//! set; anything else gets half blocks, which work everywhere. The cell
//! size comes from `TIOCGWINSZ` (crossterm's `window_size`).

use farm_core::config::ImagePreview;
use ratatui_image::FontSize;
use ratatui_image::picker::{Picker, ProtocolType};

/// Cell size used when the tty does not report pixels.
const DEFAULT_CELL: (u16, u16) = (10, 20);

/// The graphics protocol the terminal is known to support, judging by its
/// environment variables (looked up with `var`); `None` for half blocks.
/// Inside tmux or screen no protocol is assumed (they need passthrough).
pub fn protocol_from_env(var: impl Fn(&str) -> Option<String>) -> Option<ProtocolType> {
    let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    let term = var("TERM").unwrap_or_default();
    let program = var("TERM_PROGRAM").unwrap_or_default();
    if set("TMUX") || term.starts_with("screen") || term.starts_with("tmux") {
        return None;
    }
    if set("KITTY_WINDOW_ID") || term == "xterm-kitty" {
        return Some(ProtocolType::Kitty);
    }
    if term == "xterm-ghostty" || program.eq_ignore_ascii_case("ghostty") {
        return Some(ProtocolType::Kitty);
    }
    if set("WEZTERM_EXECUTABLE")
        || program == "WezTerm"
        || program == "iTerm.app"
        || var("LC_TERMINAL").as_deref() == Some("iTerm2")
        || program == "mintty"
    {
        return Some(ProtocolType::Iterm2);
    }
    if set("KONSOLE_VERSION") {
        return None;
    }
    // VTE (GNOME Terminal, Ptyxis, Tilix, ...) draws sixel from 0.76 on.
    if var("VTE_VERSION")
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|v| v >= 7600)
    {
        return Some(ProtocolType::Sixel);
    }
    if term.starts_with("foot") || term.contains("mlterm") || term.starts_with("contour") {
        return Some(ProtocolType::Sixel);
    }
    None
}

/// The size of one cell in pixels, if the tty reports it.
pub fn cell_size() -> Option<(u16, u16)> {
    let ws = crossterm::terminal::window_size().ok()?;
    if ws.columns == 0 || ws.rows == 0 || ws.width == 0 || ws.height == 0 {
        return None;
    }
    let w = ws.width / ws.columns;
    let h = ws.height / ws.rows;
    (w > 0 && h > 0).then_some((w, h))
}

/// The picker for `mode`, or `None` when images are off. `cell` is the
/// cell size in pixels, when known; without it a 10×20 cell is assumed
/// (many terminals, VTE among them, report no pixel size).
pub fn picker(
    mode: ImagePreview,
    var: impl Fn(&str) -> Option<String>,
    cell: Option<(u16, u16)>,
) -> Option<Picker> {
    let protocol = match mode {
        ImagePreview::Off => return None,
        ImagePreview::Halfblocks => ProtocolType::Halfblocks,
        ImagePreview::Kitty => ProtocolType::Kitty,
        ImagePreview::Iterm2 => ProtocolType::Iterm2,
        ImagePreview::Sixel => ProtocolType::Sixel,
        ImagePreview::Auto => protocol_from_env(var).unwrap_or(ProtocolType::Halfblocks),
    };
    let (w, h) = cell.unwrap_or(DEFAULT_CELL);
    #[allow(deprecated)]
    let mut picker = Picker::from_fontsize(FontSize::new(w, h));
    picker.set_protocol_type(protocol);
    Some(picker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| owned.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    /// Environment variables and the protocol they should select.
    type Case<'a> = (&'a [(&'a str, &'a str)], Option<ProtocolType>);

    #[test]
    fn terminals_by_environment() {
        let cases: &[Case] = &[
            (&[("TERM", "xterm-kitty")], Some(ProtocolType::Kitty)),
            (
                &[("KITTY_WINDOW_ID", "1"), ("TERM", "xterm-256color")],
                Some(ProtocolType::Kitty),
            ),
            (&[("TERM", "xterm-ghostty")], Some(ProtocolType::Kitty)),
            (&[("TERM_PROGRAM", "iTerm.app")], Some(ProtocolType::Iterm2)),
            (&[("TERM_PROGRAM", "WezTerm")], Some(ProtocolType::Iterm2)),
            (&[("TERM", "foot")], Some(ProtocolType::Sixel)),
            (&[("VTE_VERSION", "8401")], Some(ProtocolType::Sixel)),
            (&[("VTE_VERSION", "7400")], None),
            (&[("VTE_VERSION", "8401"), ("TMUX", "/tmp/x")], None),
            (&[("TERM", "xterm-256color")], None),
            (&[("TERM", "xterm-kitty"), ("TMUX", "/tmp/x")], None),
            (
                &[("TERM", "screen-256color"), ("KITTY_WINDOW_ID", "1")],
                None,
            ),
            (
                &[("KONSOLE_VERSION", "230800"), ("TERM", "xterm-256color")],
                None,
            ),
            (&[], None),
        ];
        for (vars, want) in cases {
            assert_eq!(protocol_from_env(env(vars)), *want, "{vars:?}");
        }
    }

    #[test]
    fn picker_modes() {
        let kitty = env(&[("TERM", "xterm-kitty")]);
        let p = picker(ImagePreview::Auto, &kitty, Some((9, 18))).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Kitty);
        assert_eq!((p.font_size().width, p.font_size().height), (9, 18));
        // No pixel size reported: the protocol is still used, with a default cell.
        let p = picker(ImagePreview::Auto, &kitty, None).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Kitty);
        assert_eq!((p.font_size().width, p.font_size().height), DEFAULT_CELL);
        let p = picker(ImagePreview::Auto, env(&[("TERM", "xterm-256color")]), None).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Halfblocks);
        let p = picker(ImagePreview::Halfblocks, &kitty, Some((9, 18))).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Halfblocks);
        let p = picker(ImagePreview::Sixel, env(&[]), None).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Sixel);
        assert!(picker(ImagePreview::Off, &kitty, None).is_none());
    }
}
