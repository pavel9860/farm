//! How images are drawn: the graphics protocol and cell size come from
//! asking the terminal once at startup (device attributes and a cell size
//! query, answered before any key is read), not from guessing by
//! environment variables: a terminal can be a VTE with sixel switched off.
//! A terminal that does not answer gets half blocks, which work everywhere.

use farm_core::config::ImagePreview;
use ratatui_image::FontSize;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Picker, ProtocolType};
use std::sync::OnceLock;

/// Cell size used when the terminal reports none.
const DEFAULT_CELL: (u16, u16) = (10, 20);

/// How long a terminal gets to answer; real ones answer at once.
const QUERY_TIMEOUT_MS: i32 = 500;

static PROBED: OnceLock<Option<Picker>> = OnceLock::new();

/// Asks the terminal what it can draw. Call once, in raw mode, before the
/// first event is read; later calls change nothing.
pub fn probe() {
    PROBED.get_or_init(|| {
        let options = QueryStdioOptions {
            timeout_ms: QUERY_TIMEOUT_MS,
            ..QueryStdioOptions::default()
        };
        Picker::from_query_stdio_with_options(options).ok()
    });
}

/// The picker for `mode` from what the terminal answered at startup, or
/// `None` when images are off.
pub fn terminal_picker(mode: ImagePreview) -> Option<Picker> {
    picker(mode, PROBED.get().and_then(Option::as_ref))
}

/// The picker for `mode`, or `None` when images are off. `probed` is the
/// terminal's own answer: `Auto` follows its protocol, a forced protocol
/// keeps its cell size. Without an answer: half blocks and a 10×20 cell.
pub fn picker(mode: ImagePreview, probed: Option<&Picker>) -> Option<Picker> {
    let protocol = match mode {
        ImagePreview::Off => return None,
        ImagePreview::Halfblocks => ProtocolType::Halfblocks,
        ImagePreview::Kitty => ProtocolType::Kitty,
        ImagePreview::Iterm2 => ProtocolType::Iterm2,
        ImagePreview::Sixel => ProtocolType::Sixel,
        ImagePreview::Auto => probed.map_or(ProtocolType::Halfblocks, Picker::protocol_type),
    };
    let font = probed.map_or(
        FontSize::new(DEFAULT_CELL.0, DEFAULT_CELL.1),
        Picker::font_size,
    );
    #[allow(deprecated)]
    let mut picker = Picker::from_fontsize(font);
    picker.set_protocol_type(protocol);
    Some(picker)
}

/// Whether F3 on an image should hand it to the desktop's image viewer:
/// the terminal can only show it as coarse blocks (`Auto` found no graphics
/// protocol) and a desktop session exists to open it in. Forcing a protocol
/// or `halfblocks` keeps the preview in the terminal.
pub fn prefers_external_viewer(
    mode: ImagePreview,
    protocol: ProtocolType,
    var: impl Fn(&str) -> Option<String>,
) -> bool {
    let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    mode == ImagePreview::Auto
        && protocol == ProtocolType::Halfblocks
        && (set("WAYLAND_DISPLAY") || set("DISPLAY"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(protocol: ProtocolType, cell: (u16, u16)) -> Picker {
        #[allow(deprecated)]
        let mut p = Picker::from_fontsize(FontSize::new(cell.0, cell.1));
        p.set_protocol_type(protocol);
        p
    }

    #[test]
    fn auto_follows_what_the_terminal_answered() {
        for protocol in [
            ProtocolType::Sixel,
            ProtocolType::Kitty,
            ProtocolType::Iterm2,
        ] {
            let probed = answered(protocol, (9, 18));
            let p = picker(ImagePreview::Auto, Some(&probed)).unwrap();
            assert_eq!(p.protocol_type(), protocol);
            assert_eq!((p.font_size().width, p.font_size().height), (9, 18));
        }
    }

    #[test]
    fn no_answer_means_half_blocks_with_a_default_cell() {
        let p = picker(ImagePreview::Auto, None).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Halfblocks);
        assert_eq!((p.font_size().width, p.font_size().height), DEFAULT_CELL);
    }

    #[test]
    fn blocky_terminals_with_a_desktop_use_the_external_viewer() {
        let env = |k: &str| (k == "WAYLAND_DISPLAY").then(|| "wayland-0".to_owned());
        let none = |_: &str| None;
        let (auto, blocks, sixel) = (
            ImagePreview::Auto,
            ProtocolType::Halfblocks,
            ProtocolType::Sixel,
        );
        assert!(prefers_external_viewer(auto, blocks, env));
        assert!(
            !prefers_external_viewer(auto, blocks, none),
            "ssh: no desktop"
        );
        assert!(
            !prefers_external_viewer(auto, sixel, env),
            "real pixels in the terminal"
        );
        assert!(
            !prefers_external_viewer(ImagePreview::Halfblocks, blocks, env),
            "asked for blocks"
        );
    }

    #[test]
    fn forced_modes_override_the_answer_but_keep_its_cell_size() {
        let probed = answered(ProtocolType::Kitty, (9, 18));
        let p = picker(ImagePreview::Sixel, Some(&probed)).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Sixel);
        assert_eq!((p.font_size().width, p.font_size().height), (9, 18));
        let p = picker(ImagePreview::Halfblocks, Some(&probed)).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Halfblocks);
        let p = picker(ImagePreview::Sixel, None).unwrap();
        assert_eq!(p.protocol_type(), ProtocolType::Sixel);
        assert!(picker(ImagePreview::Off, Some(&probed)).is_none());
    }
}
