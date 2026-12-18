//! `[viewer]`, `[preview]` and `[panel]`: syntax highlighting, image
//! previews and the git status column.

use super::sections::{Ctx, Value};
use toml::de::DeTable;

/// Default for [`ViewerConfig::syntax_max_size`]: 256 MiB.
pub const DEFAULT_SYNTAX_MAX_SIZE: u64 = 256 << 20;

/// `[viewer]`: the F3 viewer and the text shown by quick view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerConfig {
    /// Highlight the syntax of source files.
    pub syntax: bool,
    /// Files larger than this many bytes are shown without highlighting.
    pub syntax_max_size: u64,
}

impl Default for ViewerConfig {
    fn default() -> Self {
        ViewerConfig {
            syntax: true,
            syntax_max_size: DEFAULT_SYNTAX_MAX_SIZE,
        }
    }
}

/// How quick view shows images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImagePreview {
    /// The terminal's graphics protocol when it is known to have one,
    /// half blocks otherwise.
    #[default]
    Auto,
    /// Always half-block characters.
    Halfblocks,
    /// The kitty graphics protocol, without checking the terminal.
    Kitty,
    /// The iTerm2 inline image protocol, without checking the terminal.
    Iterm2,
    /// Sixel graphics, without checking the terminal.
    Sixel,
    /// Images are shown as text like any other file.
    Off,
}

impl ImagePreview {
    /// The setting called `name` (case-insensitive).
    pub fn from_name(name: &str) -> Option<ImagePreview> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "auto" => ImagePreview::Auto,
            "halfblocks" | "half-blocks" => ImagePreview::Halfblocks,
            "kitty" => ImagePreview::Kitty,
            "iterm2" => ImagePreview::Iterm2,
            "sixel" => ImagePreview::Sixel,
            "off" | "none" => ImagePreview::Off,
            _ => return None,
        })
    }
}

/// `[preview]`: quick view (Ctrl+Q).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewConfig {
    /// How images are shown.
    pub images: ImagePreview,
}

/// `[panel]`: file panel extras.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelConfig {
    /// Show the git status column (and the branch in the title) inside
    /// git work trees.
    pub git_status: bool,
}

impl Default for PanelConfig {
    fn default() -> Self {
        PanelConfig { git_status: true }
    }
}

/// A size: a whole number of bytes, or a string with a `K`, `M` or `G`
/// suffix (binary units, an optional trailing `B` or `iB`).
pub fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_uppercase();
    let t = t
        .strip_suffix("IB")
        .or_else(|| t.strip_suffix('B'))
        .unwrap_or(&t);
    let (digits, shift) = match t.chars().last()? {
        'K' => (&t[..t.len() - 1], 10),
        'M' => (&t[..t.len() - 1], 20),
        'G' => (&t[..t.len() - 1], 30),
        _ => (t, 0),
    };
    let n: u64 = digits.trim().parse().ok()?;
    n.checked_mul(1u64 << shift)
}

fn size(ctx: &mut Ctx<'_>, key: &str, value: &Value<'_>) -> Option<u64> {
    let found = value.get_ref();
    let parsed = if let Some(n) = found.as_integer() {
        u64::from_str_radix(n.as_str(), n.radix()).ok()
    } else if let Some(s) = found.as_str() {
        parse_size(s)
    } else {
        None
    };
    if parsed.is_none() {
        ctx.error(
            value.span(),
            format!("`{key}` must be a size in bytes, or a string like \"64M\""),
        );
    }
    parsed
}

pub(super) fn viewer(ctx: &mut Ctx<'_>, table: &DeTable<'_>, viewer: &mut ViewerConfig) {
    for (key, value) in table.iter() {
        let name: &str = key.get_ref();
        match name {
            "syntax" => {
                if let Some(b) = ctx.boolean(name, value) {
                    viewer.syntax = b;
                }
            }
            "syntax_max_size" => {
                if let Some(n) = size(ctx, name, value) {
                    viewer.syntax_max_size = n;
                }
            }
            _ => ctx.unknown(key, "[viewer]"),
        }
    }
}

pub(super) fn preview(ctx: &mut Ctx<'_>, table: &DeTable<'_>, preview: &mut PreviewConfig) {
    for (key, value) in table.iter() {
        let name: &str = key.get_ref();
        match name {
            "images" => {
                if let Some(text) = ctx.string(name, value) {
                    match ImagePreview::from_name(text) {
                        Some(mode) => preview.images = mode,
                        None => ctx.error(
                            value.span(),
                            format!(
                                "unknown image mode `{text}`; use auto, halfblocks, kitty, iterm2, sixel or off"
                            ),
                        ),
                    }
                }
            }
            _ => ctx.unknown(key, "[preview]"),
        }
    }
}

pub(super) fn panel(ctx: &mut Ctx<'_>, table: &DeTable<'_>, panel: &mut PanelConfig) {
    for (key, value) in table.iter() {
        let name: &str = key.get_ref();
        match name {
            "git_status" => {
                if let Some(b) = ctx.boolean(name, value) {
                    panel.git_status = b;
                }
            }
            _ => ctx.unknown(key, "[panel]"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("64M"), Some(64 << 20));
        assert_eq!(parse_size("64 MiB"), Some(64 << 20));
        assert_eq!(parse_size("2g"), Some(2 << 30));
        assert_eq!(parse_size("10kb"), Some(10 << 10));
        for bad in ["", "M", "-1", "1.5M", "12X", "99999999999999999999G"] {
            assert_eq!(parse_size(bad), None, "{bad:?}");
        }
    }
}
