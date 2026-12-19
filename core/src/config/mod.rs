//! The TOML config file: schema, defaults, parsing and validation.
//!
//! Parsing never fails as a whole. A file that is not valid TOML yields
//! the defaults plus one diagnostic per syntax error. In a valid file an
//! unknown key is a warning, and an invalid value is an error that leaves
//! that one setting (or rule) at its default; everything else applies.
//! [`default_config_text`] is the commented template `farm
//! --print-default-config` prints and "Edit config" starts from.

mod defaults;
mod keys;
mod media;
mod paths;
mod rules;
mod safety;
mod screen_keys;
mod sections;
mod template;
mod values;

pub use defaults::{DEFAULT_KEYS, KeymapPreset, default_bindings, terminal_limit};
pub use keys::{ACTIONS, Key, KeyChord, action};
pub use media::{
    DEFAULT_SYNTAX_MAX_SIZE, ImagePreview, PanelConfig, PreviewConfig, ViewerConfig, parse_size,
};
pub use paths::{ConfigLocation, Platform, candidates, locate};
pub use safety::{DEFAULT_COPY_BELOW, DEFAULT_KEEP, SafetyConfig};
pub use screen_keys::{
    EDITOR_ACTIONS, EDITOR_DEFAULT_KEYS, VIEWER_ACTIONS, VIEWER_DEFAULT_KEYS, editor_action,
    editor_default_bindings, viewer_action, viewer_default_bindings,
};
pub use template::default_config_text;
pub use values::{DEFAULT_DATE_FORMAT, validate_date_format};

use crate::associate::Association;
use crate::glob::Mask;
use crate::sort::SortMode;
use crate::view::ViewMode;
use std::fmt;
use std::io::{self, Read};
use std::path::Path;

/// Largest config file read, in bytes.
pub const MAX_CONFIG_BYTES: u64 = 1 << 20;

/// The whole configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    /// `[ui]`.
    pub ui: UiConfig,
    /// `[jobs]`.
    pub jobs: JobsConfig,
    /// `[viewer]`.
    pub viewer: ViewerConfig,
    /// `[preview]`.
    pub preview: PreviewConfig,
    /// `[panel]`.
    pub panel: PanelConfig,
    /// `[safety]`.
    pub safety: SafetyConfig,
    /// `[[associations]]`, in file order; later rules win.
    pub associations: Vec<AssociationRule>,
    /// `[[highlight]]`, in file order; later rules win.
    pub highlight: Vec<HighlightRule>,
    /// `[[menu]]`, the F2 user menu, in file order.
    pub menu: Vec<MenuEntry>,
    /// `[keys]` overrides, in file order; a chord appears at most once.
    pub keys: Vec<KeyBinding>,
    /// `[editor_keys]` overrides of the built-in editor's commands.
    pub editor_keys: Vec<KeyBinding>,
    /// `[viewer_keys]` overrides of the built-in viewer's commands.
    pub viewer_keys: Vec<KeyBinding>,
}

/// `[ui]`: appearance and panel defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiConfig {
    /// Theme name, normalised to its canonical spelling.
    pub theme: String,
    /// strftime-style format of the date column and info line.
    pub date_format: String,
    /// Show hidden files when farm starts.
    pub show_hidden: bool,
    /// Panel view mode when farm starts.
    pub default_view: ViewMode,
    /// Panel sort order when farm starts (`default_sort`, `sort_reverse`).
    pub default_sort: SortMode,
    /// Ask before permanently deleting.
    pub confirm_delete: bool,
    /// Ask before moving to the trash.
    pub confirm_trash: bool,
    /// Open quick view (Ctrl+Q) when farm starts.
    pub quick_view_on_start: bool,
    /// The built-in keymap `[keys]` is laid over.
    pub keymap: KeymapPreset,
}

impl Default for UiConfig {
    fn default() -> Self {
        UiConfig {
            theme: "darcula".into(),
            date_format: DEFAULT_DATE_FORMAT.into(),
            show_hidden: false,
            default_view: ViewMode::default(),
            default_sort: SortMode::default(),
            confirm_delete: true,
            confirm_trash: true,
            quick_view_on_start: false,
            keymap: KeymapPreset::Far,
        }
    }
}

/// `[jobs]`: the background job queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsConfig {
    /// Run copy and move jobs one at a time.
    pub serial: bool,
}

impl Default for JobsConfig {
    fn default() -> Self {
        JobsConfig { serial: true }
    }
}

/// One `[[associations]]` entry: what Enter does on matching files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociationRule {
    /// File-name mask.
    pub mask: Mask,
    /// What to do; an external command is a placeholder template.
    pub association: Association,
}

/// A colour named in the config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigColor {
    /// `#rrggbb`.
    Rgb(u8, u8, u8),
    /// One of the 16 ANSI colours: 0–7 normal, 8–15 bright.
    Ansi(u8),
}

/// One `[[highlight]]` entry: how matching names are drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightRule {
    /// File-name mask.
    pub mask: Mask,
    /// Foreground colour, if set.
    pub fg: Option<ConfigColor>,
    /// Draw in bold.
    pub bold: bool,
}

/// One `[[menu]]` entry of the F2 user menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    /// Hotkey that runs the entry from the open menu.
    pub key: Option<char>,
    /// Text shown in the menu.
    pub label: String,
    /// Shell command template (see the placeholder list in the template).
    pub command: String,
    /// Ask before running.
    pub confirm: bool,
}

/// One `[keys]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyBinding {
    /// The key.
    pub chord: KeyChord,
    /// An entry of [`ACTIONS`].
    pub action: &'static str,
}

/// How serious a [`Diagnostic`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The setting was ignored; its default applies.
    Error,
    /// Suspicious but harmless (unknown key, rule without effect).
    Warning,
}

/// A problem found in the config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Error or warning.
    pub severity: Severity,
    /// 1-based line and column (in characters), when known.
    pub position: Option<(usize, usize)>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((line, column)) = self.position {
            write!(f, "line {line}, column {column}: ")?;
        }
        let kind = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{kind}: {}", self.message)
    }
}

/// A parsed config and what was wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// The settings, with defaults wherever the file had nothing usable.
    pub config: Config,
    /// Problems, in file order.
    pub diagnostics: Vec<Diagnostic>,
}

impl Parsed {
    /// Whether any diagnostic is an error.
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }
}

/// Parses config `text`. `themes` are the valid theme names; a theme is
/// matched ignoring case and with `_` read as `-`.
pub fn parse(text: &str, themes: &[&str]) -> Parsed {
    sections::parse(text, themes)
}

/// Reads and parses the config file at `path`. A missing file gives the
/// defaults with no diagnostics; a file that cannot be read, is not a
/// regular file or is larger than [`MAX_CONFIG_BYTES`] gives the defaults
/// and one error.
pub fn load(path: &Path, themes: &[&str]) -> Parsed {
    match read_limited(path) {
        Ok(Some(text)) => parse(&text, themes),
        Ok(None) => Parsed::default(),
        Err(err) => Parsed {
            config: Config::default(),
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                position: None,
                message: format!("cannot read {}: {err}", path.display()),
            }],
        },
    }
}

fn read_limited(path: &Path) -> io::Result<Option<String>> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Err(io::Error::other(format!(
            "larger than {MAX_CONFIG_BYTES} bytes"
        )));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(io::Error::other(format!(
            "larger than {MAX_CONFIG_BYTES} bytes"
        )));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not valid UTF-8"))
}
