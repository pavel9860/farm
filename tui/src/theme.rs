//! Colour themes: seven truecolor presets, their degradation to 256 and
//! 16 colours, and detection of what the terminal supports.

use ratatui::style::Color;

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorCapability {
    /// 24-bit RGB.
    Truecolor,
    /// The xterm 256-colour palette.
    Indexed256,
    /// The 16 ANSI colours.
    Basic16,
}

/// Whether to use colour at all, and how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// `NO_COLOR` is set: no colours, only reverse/bold/underline.
    Monochrome,
    /// Colours degraded to this capability.
    Color(ColorCapability),
}

impl ColorMode {
    /// Detects the colour mode from environment variables, looked up with
    /// `var`: a non-empty `NO_COLOR` disables colour; `COLORTERM` of
    /// `truecolor` or `24bit` means truecolor; a `TERM` containing
    /// `256color` means 256 colours; anything else means 16.
    pub fn detect(var: impl Fn(&str) -> Option<String>) -> ColorMode {
        if var("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return ColorMode::Monochrome;
        }
        let colorterm = var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
        if colorterm == "truecolor" || colorterm == "24bit" {
            return ColorMode::Color(ColorCapability::Truecolor);
        }
        if var("TERM").is_some_and(|t| t.contains("256color")) {
            return ColorMode::Color(ColorCapability::Indexed256);
        }
        ColorMode::Color(ColorCapability::Basic16)
    }
}

/// Names of the presets, in menu order; indices match [`Theme::preset`].
pub const THEME_NAMES: [&str; 7] = [
    "darcula",
    "dark-umber",
    "grayscale",
    "mac-console",
    "dos",
    "claude-light",
    "claude-dark",
];

/// The colours of one theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Screen background.
    pub bg: Color,
    /// Panel background.
    pub panel_bg: Color,
    /// Column header and dialog background.
    pub header_bg: Color,
    /// Column header text; also directories.
    pub header_text: Color,
    /// Panel and dialog borders.
    pub border: Color,
    /// Ordinary text.
    pub text: Color,
    /// Secondary text.
    pub text_dim: Color,
    /// Cursor bar background.
    pub selected_bg: Color,
    /// Cursor bar text.
    pub selected_text: Color,
    /// Selected entries, titles and highlights.
    pub accent: Color,
    /// Status and command line background.
    pub status_bg: Color,
    /// Status and command line text.
    pub status_text: Color,
    /// Function-key bar background.
    pub fkey_bg: Color,
    /// Function-key number background.
    pub fkey_num_bg: Color,
    /// Function-key number text.
    pub fkey_num_text: Color,
    /// Function-key label text.
    pub fkey_text: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

impl Theme {
    /// The preset at `index` of [`THEME_NAMES`] (wrapping around).
    pub fn preset(index: usize) -> Theme {
        match index % THEME_NAMES.len() {
            0 => Theme::darcula(),
            1 => Theme::dark_umber(),
            2 => Theme::grayscale(),
            3 => Theme::mac_console(),
            4 => Theme::dos(),
            5 => Theme::claude_light(),
            _ => Theme::claude_dark(),
        }
    }

    /// The index in [`THEME_NAMES`] of the preset called `name`, ignoring
    /// case and treating `_` like `-`.
    pub fn index_of(name: &str) -> Option<usize> {
        let wanted = name.trim().to_ascii_lowercase().replace('_', "-");
        THEME_NAMES.iter().position(|n| *n == wanted)
    }

    /// Neutral grays.
    pub const fn grayscale() -> Self {
        Self {
            bg: rgb(0x1c1c1c),
            panel_bg: rgb(0x232323),
            header_bg: rgb(0x2e2e2e),
            header_text: rgb(0xe0e0e0),
            border: rgb(0x4d4d4d),
            text: rgb(0xd4d4d4),
            text_dim: rgb(0x8a8a8a),
            selected_bg: rgb(0xe6e6e6),
            selected_text: rgb(0x1c1c1c),
            accent: rgb(0xffffff),
            status_bg: rgb(0x141414),
            status_text: rgb(0xb0b0b0),
            fkey_bg: rgb(0x2e2e2e),
            fkey_num_bg: rgb(0x555555),
            fkey_num_text: rgb(0xffffff),
            fkey_text: rgb(0xcfcfcf),
        }
    }

    /// Warm browns.
    pub const fn dark_umber() -> Self {
        Self {
            bg: rgb(0x201a14),
            panel_bg: rgb(0x2c2419),
            header_bg: rgb(0x3a2f20),
            header_text: rgb(0xf0e4cc),
            border: rgb(0x5c4c38),
            text: rgb(0xe8dcc8),
            text_dim: rgb(0xa89478),
            selected_bg: rgb(0xa3763a),
            selected_text: rgb(0x1a1510),
            accent: rgb(0xe0a94f),
            status_bg: rgb(0x171310),
            status_text: rgb(0xc2ac86),
            fkey_bg: rgb(0x3a2f20),
            fkey_num_bg: rgb(0x6b5636),
            fkey_num_text: rgb(0xf0dcae),
            fkey_text: rgb(0xd8c8a8),
        }
    }

    /// JetBrains Darcula.
    pub const fn darcula() -> Self {
        Self {
            bg: rgb(0x262626),
            panel_bg: rgb(0x2b2b2b),
            header_bg: rgb(0x3c3f41),
            header_text: rgb(0xd0d0d0),
            border: rgb(0x555555),
            text: rgb(0xa9b7c6),
            text_dim: rgb(0x6b7a89),
            selected_bg: rgb(0x214283),
            selected_text: rgb(0xffffff),
            accent: rgb(0xcc7832),
            status_bg: rgb(0x212121),
            status_text: rgb(0xa9b7c6),
            fkey_bg: rgb(0x3c3f41),
            fkey_num_bg: rgb(0xcc7832),
            fkey_num_text: rgb(0x2b2b2b),
            fkey_text: rgb(0xa9b7c6),
        }
    }

    /// macOS dark terminal.
    pub const fn mac_console() -> Self {
        Self {
            bg: rgb(0x1c1c1e),
            panel_bg: rgb(0x232325),
            header_bg: rgb(0x2c2c2e),
            header_text: rgb(0xf0f0f2),
            border: rgb(0x38383a),
            text: rgb(0xe5e5e7),
            text_dim: rgb(0x8e8e93),
            selected_bg: rgb(0x0a84ff),
            selected_text: rgb(0xffffff),
            accent: rgb(0x0a84ff),
            status_bg: rgb(0x171718),
            status_text: rgb(0x98989d),
            fkey_bg: rgb(0x2c2c2e),
            fkey_num_bg: rgb(0x48484a),
            fkey_num_text: rgb(0xffffff),
            fkey_text: rgb(0xd0d0d2),
        }
    }

    /// Classic blue DOS commander.
    pub const fn dos() -> Self {
        Self {
            bg: rgb(0x000088),
            panel_bg: rgb(0x0000aa),
            header_bg: rgb(0x0000aa),
            header_text: rgb(0xffffff),
            border: rgb(0xaaaaaa),
            text: rgb(0xaaaaaa),
            text_dim: rgb(0x7777aa),
            selected_bg: rgb(0xaaaaaa),
            selected_text: rgb(0x0000aa),
            accent: rgb(0xffff55),
            status_bg: rgb(0x000055),
            status_text: rgb(0xaaaaaa),
            fkey_bg: rgb(0x000000),
            fkey_num_bg: rgb(0xaaaaaa),
            fkey_num_text: rgb(0x000000),
            fkey_text: rgb(0x00aaaa),
        }
    }

    /// Claude, light.
    pub const fn claude_light() -> Self {
        Self {
            bg: rgb(0xf4f3ee),
            panel_bg: rgb(0xffffff),
            header_bg: rgb(0xf0efe8),
            header_text: rgb(0x3d3d3a),
            border: rgb(0xe5e3db),
            text: rgb(0x3d3d3a),
            text_dim: rgb(0x8a8a82),
            selected_bg: rgb(0xda7756),
            selected_text: rgb(0xffffff),
            accent: rgb(0xda7756),
            status_bg: rgb(0xebe9e0),
            status_text: rgb(0x6b6a62),
            fkey_bg: rgb(0xf0efe8),
            fkey_num_bg: rgb(0xda7756),
            fkey_num_text: rgb(0xffffff),
            fkey_text: rgb(0x4a4942),
        }
    }

    /// Claude, dark.
    pub const fn claude_dark() -> Self {
        Self {
            bg: rgb(0x262624),
            panel_bg: rgb(0x2e2e2b),
            header_bg: rgb(0x33332f),
            header_text: rgb(0xe8e6dd),
            border: rgb(0x45443f),
            text: rgb(0xe0ded4),
            text_dim: rgb(0x8f8d84),
            selected_bg: rgb(0xda7756),
            selected_text: rgb(0xffffff),
            accent: rgb(0xda7756),
            status_bg: rgb(0x201f1c),
            status_text: rgb(0xa8a69c),
            fkey_bg: rgb(0x33332f),
            fkey_num_bg: rgb(0xda7756),
            fkey_num_text: rgb(0x2e2e2b),
            fkey_text: rgb(0xd0cec4),
        }
    }

    /// This theme with every colour mapped to what `capability` can show.
    pub fn degrade(&self, capability: ColorCapability) -> Self {
        match capability {
            ColorCapability::Truecolor => *self,
            ColorCapability::Indexed256 => self.map(degrade_256),
            ColorCapability::Basic16 => self.map(degrade_16),
        }
    }

    fn map(&self, f: fn(Color) -> Color) -> Self {
        Self {
            bg: f(self.bg),
            panel_bg: f(self.panel_bg),
            header_bg: f(self.header_bg),
            header_text: f(self.header_text),
            border: f(self.border),
            text: f(self.text),
            text_dim: f(self.text_dim),
            selected_bg: f(self.selected_bg),
            selected_text: f(self.selected_text),
            accent: f(self.accent),
            status_bg: f(self.status_bg),
            status_text: f(self.status_text),
            fkey_bg: f(self.fkey_bg),
            fkey_num_bg: f(self.fkey_num_bg),
            fkey_num_text: f(self.fkey_num_text),
            fkey_text: f(self.fkey_text),
        }
    }
}

/// `c` mapped to what `capability` can show.
pub fn degrade_color(c: Color, capability: ColorCapability) -> Color {
    match capability {
        ColorCapability::Truecolor => c,
        ColorCapability::Indexed256 => degrade_256(c),
        ColorCapability::Basic16 => degrade_16(c),
    }
}

/// Standard xterm 6x6x6 color cube (indices 16-231) -- well-established
/// terminal convention, not invented here.
fn degrade_256(c: Color) -> Color {
    let (r, g, b) = match c {
        Color::Rgb(r, g, b) => (r, g, b),
        other => return other,
    };
    let r6 = (r as u32 * 5 / 255) as u8;
    let g6 = (g as u32 * 5 / 255) as u8;
    let b6 = (b as u32 * 5 / 255) as u8;
    Color::Indexed(16 + 36 * r6 + 6 * g6 + b6)
}

/// Nearest of the 16 standard ANSI colors by Euclidean RGB distance.
/// Approximate xterm default palette values -- a standard reference
/// point, not this project's invention.
fn degrade_16(c: Color) -> Color {
    let (r, g, b) = match c {
        Color::Rgb(r, g, b) => (r as i32, g as i32, b as i32),
        other => return other,
    };
    const PALETTE: [(Color, (i32, i32, i32)); 16] = [
        (Color::Black, (0, 0, 0)),
        (Color::Red, (128, 0, 0)),
        (Color::Green, (0, 128, 0)),
        (Color::Yellow, (128, 128, 0)),
        (Color::Blue, (0, 0, 128)),
        (Color::Magenta, (128, 0, 128)),
        (Color::Cyan, (0, 128, 128)),
        (Color::Gray, (192, 192, 192)),
        (Color::DarkGray, (128, 128, 128)),
        (Color::LightRed, (255, 0, 0)),
        (Color::LightGreen, (0, 255, 0)),
        (Color::LightYellow, (255, 255, 0)),
        (Color::LightBlue, (0, 0, 255)),
        (Color::LightMagenta, (255, 0, 255)),
        (Color::LightCyan, (0, 255, 255)),
        (Color::White, (255, 255, 255)),
    ];
    PALETTE
        .iter()
        .min_by_key(|(_, (pr, pg, pb))| {
            let (dr, dg, db) = (r - pr, g - pg, b - pb);
            dr * dr + dg * dg + db * db
        })
        .map(|(color, _)| *color)
        .unwrap_or(Color::White)
}
