//! Semantic styles derived from a [`Theme`] and the terminal's colour mode.
//!
//! Rendering code asks for a role ("cursor row", "dialog border") rather
//! than a colour, so monochrome terminals (`NO_COLOR`) get a usable screen
//! built from reverse video, bold and underline alone.

use crate::syntax_style::SyntaxPalette;
use crate::theme::{ColorMode, THEME_NAMES, Theme};
use farm_core::git::GitKind;
use farm_core::viewer::SyntaxRole;
use ratatui::style::{Color, Modifier, Style};

/// Styles for every screen element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Styles {
    theme: Theme,
    color: bool,
    theme_index: usize,
    palette: SyntaxPalette,
}

impl Styles {
    /// Styles for the preset `theme_index` of [`THEME_NAMES`] under `mode`.
    pub fn new(theme_index: usize, mode: ColorMode) -> Styles {
        let theme_index = theme_index % THEME_NAMES.len();
        let base = Theme::preset(theme_index);
        let (theme, color) = match mode {
            ColorMode::Monochrome => (base, false),
            ColorMode::Color(cap) => (base.degrade(cap), true),
        };
        Styles {
            theme,
            color,
            theme_index,
            palette: SyntaxPalette::new(theme_index, mode),
        }
    }

    /// Index of the preset in use.
    pub fn theme_index(&self) -> usize {
        self.theme_index
    }

    /// Name of the preset in use.
    pub fn theme_name(&self) -> &'static str {
        THEME_NAMES[self.theme_index]
    }

    /// Text with syntax `role`, on `base`.
    pub fn syntax(&self, base: Style, role: SyntaxRole) -> Style {
        base.patch(self.palette.role(role))
    }

    /// A git status mark of `kind`, on `base`.
    pub fn git(&self, base: Style, kind: GitKind) -> Style {
        base.patch(self.palette.git(kind))
    }

    /// Whether colours are used at all.
    pub fn has_color(&self) -> bool {
        self.color
    }

    fn colors(&self, fg: Color, bg: Color) -> Style {
        if self.color {
            Style::new().fg(fg).bg(bg)
        } else {
            Style::new()
        }
    }

    /// Plain text on the screen background.
    pub fn screen(&self) -> Style {
        self.colors(self.theme.text, self.theme.bg)
    }

    /// Ordinary panel text.
    pub fn panel(&self) -> Style {
        self.colors(self.theme.text, self.theme.panel_bg)
    }

    /// Secondary panel text (column separators, info line labels).
    pub fn dim(&self) -> Style {
        self.colors(self.theme.text_dim, self.theme.panel_bg)
    }

    /// Directory names.
    pub fn directory(&self) -> Style {
        self.colors(self.theme.header_text, self.theme.panel_bg)
            .add_modifier(Modifier::BOLD)
    }

    /// Panel borders; the focused panel's are highlighted.
    pub fn border(&self, active: bool) -> Style {
        let fg = if active {
            self.theme.accent
        } else {
            self.theme.border
        };
        self.colors(fg, self.theme.panel_bg)
    }

    /// Panel title (the directory path).
    pub fn title(&self, active: bool) -> Style {
        if active {
            self.cursor()
        } else {
            self.colors(self.theme.header_text, self.theme.panel_bg)
        }
    }

    /// Column header row.
    pub fn header(&self) -> Style {
        self.colors(self.theme.accent, self.theme.panel_bg)
            .add_modifier(Modifier::BOLD)
    }

    /// The cursor bar.
    pub fn cursor(&self) -> Style {
        if self.color {
            Style::new()
                .fg(self.theme.selected_text)
                .bg(self.theme.selected_bg)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }

    /// Applies the "selected entry" marking on top of `base`.
    pub fn selected(&self, base: Style) -> Style {
        let marked = base.add_modifier(Modifier::BOLD);
        if self.color {
            marked.fg(self.theme.accent)
        } else {
            marked
        }
    }

    /// Applies the "recently changed" marking on top of `base`.
    pub fn changed(&self, base: Style) -> Style {
        base.add_modifier(Modifier::UNDERLINED)
    }

    /// Status line above the command line.
    pub fn status(&self) -> Style {
        self.colors(self.theme.status_text, self.theme.status_bg)
    }

    /// Error messages in the status line.
    pub fn error(&self) -> Style {
        if self.color {
            Style::new()
                .fg(self.theme.accent)
                .bg(self.theme.status_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        }
    }

    /// The command line.
    pub fn command_line(&self) -> Style {
        self.colors(self.theme.text, self.theme.bg)
    }

    /// Function-key numbers in the key bar.
    pub fn fkey_number(&self) -> Style {
        self.colors(self.theme.fkey_num_text, self.theme.fkey_num_bg)
    }

    /// Function-key labels in the key bar.
    pub fn fkey_label(&self) -> Style {
        if self.color {
            Style::new().fg(self.theme.fkey_text).bg(self.theme.fkey_bg)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }

    /// Dialog body.
    pub fn dialog(&self) -> Style {
        self.colors(self.theme.header_text, self.theme.header_bg)
    }

    /// Dialog frame and title.
    pub fn dialog_border(&self) -> Style {
        self.colors(self.theme.accent, self.theme.header_bg)
            .add_modifier(Modifier::BOLD)
    }

    /// Focused button, checkbox or menu item in a dialog.
    pub fn focus(&self) -> Style {
        self.cursor()
    }

    /// A text input field.
    pub fn input(&self) -> Style {
        if self.color {
            Style::new().fg(self.theme.text).bg(self.theme.panel_bg)
        } else {
            Style::new().add_modifier(Modifier::UNDERLINED)
        }
    }

    /// A search match in the viewer.
    pub fn highlight(&self) -> Style {
        if self.color {
            Style::new()
                .fg(self.theme.selected_text)
                .bg(self.theme.accent)
        } else {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }

    /// The filled part of a progress bar.
    pub fn progress_done(&self) -> Style {
        self.cursor()
    }
}
