//! Colours for syntax roles and git states, per theme and colour mode.
//!
//! Each theme has a hand-picked truecolor palette; 256-colour terminals get
//! it through the xterm cube, 16-colour terminals a per-theme pick of ANSI
//! colours (nearest-colour matching turns most mid-tone hues into gray),
//! and monochrome terminals bold/italic/underline only. A colour that
//! degrades onto the panel background falls back to the text colour.

use crate::theme::{ColorCapability, ColorMode, THEME_NAMES, Theme, degrade_color};
use farm_core::git::GitKind;
use farm_core::viewer::SyntaxRole;
use ratatui::style::{Color, Modifier, Style};

/// Base hues a palette is built from.
#[derive(Debug, Clone, Copy)]
struct Hues {
    comment: Color,
    string: Color,
    number: Color,
    keyword: Color,
    function: Color,
    kind: Color,
    constant: Color,
    tag: Color,
    inserted: Color,
    deleted: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

#[allow(clippy::too_many_arguments)]
const fn hues(
    comment: u32,
    string: u32,
    number: u32,
    keyword: u32,
    function: u32,
    kind: u32,
    constant: u32,
    tag: u32,
    inserted: u32,
    deleted: u32,
) -> Hues {
    Hues {
        comment: rgb(comment),
        string: rgb(string),
        number: rgb(number),
        keyword: rgb(keyword),
        function: rgb(function),
        kind: rgb(kind),
        constant: rgb(constant),
        tag: rgb(tag),
        inserted: rgb(inserted),
        deleted: rgb(deleted),
    }
}

/// Truecolor hues of the preset at `index` of [`THEME_NAMES`].
fn truecolor(index: usize) -> Hues {
    match index % THEME_NAMES.len() {
        // darcula
        0 => hues(
            0x808080, 0x6a8759, 0x6897bb, 0xcc7832, 0xffc66d, 0xb5b6e3, 0x9876aa, 0xe8bf6a,
            0x629755, 0xbc3f3c,
        ),
        // dark-umber
        1 => hues(
            0x8a7a62, 0xa8b86b, 0xd9a066, 0xe0a94f, 0xf0d28c, 0xc9a27e, 0xd98c6b, 0xe0a94f,
            0x9aae5c, 0xd0675a,
        ),
        // grayscale
        2 => hues(
            0x7a7a7a, 0xbdbdbd, 0xeeeeee, 0xffffff, 0xf0f0f0, 0xdadada, 0xe4e4e4, 0xffffff,
            0xc8c8c8, 0x9a9a9a,
        ),
        // mac-console
        3 => hues(
            0x7f8c98, 0xfc6a5d, 0xd0bf69, 0xfc5fa3, 0x67b7a4, 0x5dd8ff, 0xd0a8ff, 0x5dd8ff,
            0x67b7a4, 0xfc6a5d,
        ),
        // dos
        4 => hues(
            0x8888cc, 0x55ffff, 0x55ff55, 0xffffff, 0xffff55, 0xff55ff, 0xff5555, 0xffff55,
            0x55ff55, 0xff5555,
        ),
        // claude-light
        5 => hues(
            0x8a8a82, 0x5a7d2a, 0xb5541f, 0xc0553a, 0x3d6da8, 0x8a5a9e, 0x2f7f86, 0x3d6da8,
            0x4f7a28, 0xb33a3a,
        ),
        // claude-dark
        _ => hues(
            0x8f8d84, 0xa3be8c, 0xe5a663, 0xda7756, 0xe8c27a, 0x88b4d4, 0xc4a7e7, 0xda7756,
            0xa3be8c, 0xe06c6c,
        ),
    }
}

/// ANSI hues for 16-colour terminals.
fn basic(index: usize) -> Hues {
    use Color::*;
    let h = |c, s, n, k, f, t, co, tag, i, d| Hues {
        comment: c,
        string: s,
        number: n,
        keyword: k,
        function: f,
        kind: t,
        constant: co,
        tag,
        inserted: i,
        deleted: d,
    };
    match index % THEME_NAMES.len() {
        // grayscale
        2 => h(
            DarkGray, Gray, White, White, White, Gray, White, White, Gray, DarkGray,
        ),
        // dos: blue background
        4 => h(
            Cyan,
            LightCyan,
            LightGreen,
            White,
            Yellow,
            LightMagenta,
            LightRed,
            Yellow,
            LightGreen,
            LightRed,
        ),
        // claude-light: light background
        5 => h(
            DarkGray, Green, Red, Magenta, Blue, Magenta, Cyan, Blue, Green, Red,
        ),
        _ => h(
            DarkGray,
            Green,
            Cyan,
            Yellow,
            LightYellow,
            LightCyan,
            LightMagenta,
            LightBlue,
            Green,
            LightRed,
        ),
    }
}

/// Text styles of every [`SyntaxRole`] and [`GitKind`] for one theme and
/// colour mode. Styles carry a foreground and modifiers only, so they
/// patch the background of whatever they are drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxPalette {
    roles: [Style; 16],
    git: [Style; 5],
}

fn role_index(role: SyntaxRole) -> usize {
    match role {
        SyntaxRole::Comment => 0,
        SyntaxRole::String => 1,
        SyntaxRole::Escape => 2,
        SyntaxRole::Number => 3,
        SyntaxRole::Constant => 4,
        SyntaxRole::Keyword => 5,
        SyntaxRole::Operator => 6,
        SyntaxRole::Function => 7,
        SyntaxRole::Type => 8,
        SyntaxRole::Tag => 9,
        SyntaxRole::Attribute => 10,
        SyntaxRole::Heading => 11,
        SyntaxRole::Inserted => 12,
        SyntaxRole::Deleted => 13,
        SyntaxRole::Invalid => 14,
        SyntaxRole::Punctuation => 15,
    }
}

fn git_index(kind: GitKind) -> usize {
    match kind {
        GitKind::Conflicted => 0,
        GitKind::Modified => 1,
        GitKind::Staged => 2,
        GitKind::Untracked => 3,
        GitKind::Ignored => 4,
    }
}

impl SyntaxPalette {
    /// The palette of preset `theme_index` under `mode`.
    pub fn new(theme_index: usize, mode: ColorMode) -> SyntaxPalette {
        let cap = match mode {
            ColorMode::Monochrome => return SyntaxPalette::monochrome(),
            ColorMode::Color(cap) => cap,
        };
        let theme = Theme::preset(theme_index).degrade(cap);
        let hues = match cap {
            ColorCapability::Basic16 => basic(theme_index),
            other => {
                let h = truecolor(theme_index);
                let d = |c: Color| degrade_color(c, other);
                Hues {
                    comment: d(h.comment),
                    string: d(h.string),
                    number: d(h.number),
                    keyword: d(h.keyword),
                    function: d(h.function),
                    kind: d(h.kind),
                    constant: d(h.constant),
                    tag: d(h.tag),
                    inserted: d(h.inserted),
                    deleted: d(h.deleted),
                }
            }
        };
        let fg = |c: Color| {
            let c = if c == theme.panel_bg { theme.text } else { c };
            Style::new().fg(c)
        };
        let plain = Style::new();
        let roles = [
            fg(hues.comment).add_modifier(Modifier::ITALIC),
            fg(hues.string),
            fg(hues.constant),
            fg(hues.number),
            fg(hues.constant),
            fg(hues.keyword),
            plain,
            fg(hues.function),
            fg(hues.kind),
            fg(hues.tag),
            fg(hues.function),
            fg(hues.keyword).add_modifier(Modifier::BOLD),
            fg(hues.inserted),
            fg(hues.deleted),
            fg(hues.deleted).add_modifier(Modifier::UNDERLINED),
            plain,
        ];
        let git = [
            fg(hues.deleted).add_modifier(Modifier::BOLD),
            fg(hues.keyword),
            fg(hues.inserted),
            fg(hues.function),
            fg(theme.text_dim),
        ];
        SyntaxPalette { roles, git }
    }

    fn monochrome() -> SyntaxPalette {
        let plain = Style::new();
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut roles = [plain; 16];
        roles[role_index(SyntaxRole::Comment)] = Style::new().add_modifier(Modifier::ITALIC);
        roles[role_index(SyntaxRole::Keyword)] = bold;
        roles[role_index(SyntaxRole::Heading)] = bold.add_modifier(Modifier::UNDERLINED);
        roles[role_index(SyntaxRole::Invalid)] = Style::new().add_modifier(Modifier::UNDERLINED);
        roles[role_index(SyntaxRole::Deleted)] = Style::new().add_modifier(Modifier::CROSSED_OUT);
        let git = [
            bold.add_modifier(Modifier::UNDERLINED),
            bold,
            plain,
            plain,
            Style::new().add_modifier(Modifier::DIM),
        ];
        SyntaxPalette { roles, git }
    }

    /// The style of text with `role`.
    pub fn role(&self, role: SyntaxRole) -> Style {
        self.roles[role_index(role)]
    }

    /// The style of a git status mark of `kind`.
    pub fn git(&self, kind: GitKind) -> Style {
        self.git[git_index(kind)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [SyntaxRole; 4] = [
        SyntaxRole::Comment,
        SyntaxRole::String,
        SyntaxRole::Keyword,
        SyntaxRole::Number,
    ];

    fn fg(s: Style) -> Option<Color> {
        s.fg
    }

    #[test]
    fn colours_follow_the_colour_mode() {
        for theme in 0..THEME_NAMES.len() {
            let tc = SyntaxPalette::new(theme, ColorMode::Color(ColorCapability::Truecolor));
            let c256 = SyntaxPalette::new(theme, ColorMode::Color(ColorCapability::Indexed256));
            let c16 = SyntaxPalette::new(theme, ColorMode::Color(ColorCapability::Basic16));
            let mono = SyntaxPalette::new(theme, ColorMode::Monochrome);
            let bg16 = Theme::preset(theme)
                .degrade(ColorCapability::Basic16)
                .panel_bg;
            let bg256 = Theme::preset(theme)
                .degrade(ColorCapability::Indexed256)
                .panel_bg;
            for role in ALL {
                assert!(
                    matches!(fg(tc.role(role)), Some(Color::Rgb(..))),
                    "{theme} {role:?}"
                );
                assert!(
                    matches!(fg(c256.role(role)), Some(Color::Indexed(_))),
                    "{theme} {role:?}"
                );
                let c = fg(c16.role(role)).unwrap();
                assert!(
                    !matches!(c, Color::Rgb(..) | Color::Indexed(_)),
                    "{theme} {role:?}"
                );
                assert_ne!(c, bg16, "{theme} {role:?} on the background");
                assert_ne!(fg(c256.role(role)), Some(bg256), "{theme} {role:?}");
                assert_eq!(fg(mono.role(role)), None);
                assert_eq!(mono.role(role).bg, None);
            }
            // Comments and keywords stay distinguishable without colour.
            assert!(
                mono.role(SyntaxRole::Comment)
                    .add_modifier
                    .contains(Modifier::ITALIC)
            );
            assert!(
                mono.role(SyntaxRole::Keyword)
                    .add_modifier
                    .contains(Modifier::BOLD)
            );
            // Strings and keywords differ in colour in every coloured mode.
            for p in [tc, c256, c16] {
                if theme != 2 {
                    assert_ne!(
                        p.role(SyntaxRole::String),
                        p.role(SyntaxRole::Keyword),
                        "{theme}"
                    );
                }
                assert_ne!(p.git(GitKind::Modified), p.git(GitKind::Ignored));
            }
        }
    }

    #[test]
    fn darcula_truecolor_values() {
        let p = SyntaxPalette::new(0, ColorMode::Color(ColorCapability::Truecolor));
        assert_eq!(
            fg(p.role(SyntaxRole::Keyword)),
            Some(Color::Rgb(0xcc, 0x78, 0x32))
        );
        assert_eq!(
            fg(p.role(SyntaxRole::String)),
            Some(Color::Rgb(0x6a, 0x87, 0x59))
        );
        assert_eq!(p.role(SyntaxRole::Operator), Style::new());
    }
}
