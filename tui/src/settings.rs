//! The config file as the UI uses it: loading with farm's theme names, the
//! date column format, and per-file-type highlight styles.

use crate::theme::{ColorMode, THEME_NAMES, degrade_color};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use farm_core::config::{self, Config, ConfigColor, Diagnostic, HighlightRule, Platform, Severity};
use farm_core::glob::Mask;
use ratatui::style::{Color, Modifier, Style};
use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Widest date column, in cells.
const MAX_DATE_WIDTH: u16 = 40;

/// A config as handed to the app: settings, problems, and the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedConfig {
    /// The settings (defaults where the file had nothing usable).
    pub config: Config,
    /// Problems found while loading.
    pub diagnostics: Vec<Diagnostic>,
    /// The file that was read, or where "Edit config" creates one; `None`
    /// when no location can be determined.
    pub path: Option<PathBuf>,
}

impl LoadedConfig {
    /// Finds and reads this platform's config file, looking environment
    /// variables up with `env`. No file means the defaults.
    pub fn discover(env: impl Fn(&str) -> Option<OsString>) -> LoadedConfig {
        match config::locate(Platform::current(), env, Path::is_file) {
            Some(loc) if loc.exists => LoadedConfig::from_file(loc.path),
            Some(loc) => LoadedConfig {
                path: Some(loc.path),
                ..LoadedConfig::default()
            },
            None => LoadedConfig::default(),
        }
    }

    /// Reads and parses the config file at `path`.
    pub fn from_file(path: PathBuf) -> LoadedConfig {
        let parsed = config::load(&path, &THEME_NAMES);
        LoadedConfig {
            config: parsed.config,
            diagnostics: parsed.diagnostics,
            path: Some(path),
        }
    }

    /// Parses config `text` as if it had been read from `path`.
    pub fn from_text(text: &str, path: Option<PathBuf>) -> LoadedConfig {
        let parsed = config::parse(text, &THEME_NAMES);
        LoadedConfig {
            config: parsed.config,
            diagnostics: parsed.diagnostics,
            path,
        }
    }

    /// Whether any diagnostic is an error.
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }
}

/// The commented default config with farm's theme names.
pub fn default_config_text() -> String {
    config::default_config_text(&THEME_NAMES)
}

/// `t` in local time formatted with strftime-style `format`; blanks when
/// the time is unknown or the format cannot render it.
pub fn format_date(format: &str, t: Option<SystemTime>) -> String {
    let mut out = String::new();
    if let Some(t) = t
        && write!(out, "{}", DateTime::<Local>::from(t).format(format)).is_err()
    {
        out.clear();
    }
    out
}

/// The date column format and the column width it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateFormat {
    format: String,
    width: u16,
}

impl DateFormat {
    /// A format and its width: the widest rendering of sample dates that
    /// cover every month and weekday name, capped at 40 cells.
    pub fn new(format: &str) -> DateFormat {
        let widest = (1..=12u32)
            .filter_map(|month| {
                NaiveDate::from_ymd_opt(2026, month, 22 + month % 7)
                    .and_then(|d| d.and_hms_opt(23, 59, 59))
            })
            .map(|naive| {
                let t = SystemTime::from(Utc.from_utc_datetime(&naive));
                crate::text::width(&format_date(format, Some(t)))
            })
            .max()
            .unwrap_or(0);
        DateFormat {
            format: format.to_owned(),
            width: u16::try_from(widest)
                .unwrap_or(u16::MAX)
                .clamp(1, MAX_DATE_WIDTH),
        }
    }

    /// Cells the date column needs.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// The strftime-style format.
    pub fn as_str(&self) -> &str {
        &self.format
    }

    /// `t` formatted, or blanks when unknown.
    pub fn format(&self, t: Option<SystemTime>) -> String {
        format_date(&self.format, t)
    }
}

impl Default for DateFormat {
    fn default() -> Self {
        DateFormat::new(config::DEFAULT_DATE_FORMAT)
    }
}

/// Terminal colours for the 16 ANSI indices of [`ConfigColor::Ansi`].
const ANSI: [Color; 16] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

/// Per-file-type name styles from `[[highlight]]`.
#[derive(Debug, Clone, Default)]
pub struct Highlighter {
    rules: Vec<(Mask, Option<Color>, bool)>,
}

impl Highlighter {
    /// Rules ready for drawing under `mode`: colours are degraded to what
    /// the terminal shows and dropped entirely without colour.
    pub fn new(rules: &[HighlightRule], mode: ColorMode) -> Highlighter {
        let color = |c: ConfigColor| match (mode, c) {
            (ColorMode::Monochrome, _) => None,
            (ColorMode::Color(cap), ConfigColor::Rgb(r, g, b)) => {
                Some(degrade_color(Color::Rgb(r, g, b), cap))
            }
            (ColorMode::Color(_), ConfigColor::Ansi(i)) => ANSI.get(usize::from(i)).copied(),
        };
        Highlighter {
            rules: rules
                .iter()
                .map(|r| (r.mask.clone(), r.fg.and_then(color), r.bold))
                .collect(),
        }
    }

    /// `base` restyled by the last rule whose mask matches `name`.
    pub fn apply(&self, name: &OsStr, base: Style) -> Style {
        let Some((_, fg, bold)) = self.rules.iter().rev().find(|(m, ..)| m.matches(name)) else {
            return base;
        };
        let style = fg.map_or(base, |c| base.fg(c));
        if *bold {
            style.add_modifier(Modifier::BOLD)
        } else {
            style
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ColorCapability;

    #[test]
    fn date_width_follows_the_format() {
        assert_eq!(DateFormat::default().width(), 16);
        assert_eq!(DateFormat::new("%d.%m.%y").width(), 8);
        assert_eq!(
            DateFormat::new("%B %d").width(),
            "September 22".len() as u16
        );
        assert_eq!(DateFormat::new(&"%Y".repeat(30)).width(), MAX_DATE_WIDTH);
        assert_eq!(DateFormat::default().format(None), "");
    }

    #[test]
    fn unrenderable_formats_give_blanks() {
        assert_eq!(format_date("%Q", Some(SystemTime::UNIX_EPOCH)), "");
        assert_eq!(DateFormat::new("%Q").width(), 1);
    }

    #[test]
    fn highlight_colours_degrade_and_vanish_without_colour() {
        let parsed = LoadedConfig::from_text(
            "[[highlight]]\nmask = \"*.rs\"\nfg = \"#ff0000\"\n[[highlight]]\nmask = \"main.*\"\nbold = true\n",
            None,
        );
        let rules = &parsed.config.highlight;
        let base = Style::new().fg(Color::White);
        let true_color = Highlighter::new(rules, ColorMode::Color(ColorCapability::Truecolor));
        assert_eq!(
            true_color.apply(OsStr::new("a.rs"), base),
            base.fg(Color::Rgb(255, 0, 0))
        );
        assert_eq!(
            true_color.apply(OsStr::new("main.rs"), base),
            base.add_modifier(Modifier::BOLD),
            "the later rule wins"
        );
        assert_eq!(true_color.apply(OsStr::new("a.txt"), base), base);
        let basic = Highlighter::new(rules, ColorMode::Color(ColorCapability::Basic16));
        assert_eq!(
            basic.apply(OsStr::new("a.rs"), base),
            base.fg(Color::LightRed)
        );
        let mono = Highlighter::new(rules, ColorMode::Monochrome);
        assert_eq!(mono.apply(OsStr::new("a.rs"), base), base);
    }
}
