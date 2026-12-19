//! The config file in the running app: applying it at startup, F9 > Edit
//! config with the reload after the editor exits, and the F2 user menu.

use super::App;
use super::dialog::{Confirm, ConfirmKind, Dialog, Menu, MenuKind, Message};
use crate::editor_keymap::{EditorKeymap, ViewerKeymap};
use crate::event::Effect;
use crate::keymap::Keymap;
use crate::placeholders::{CommandContext, ExpandError, expand, expand_association};
use crate::settings::{DateFormat, Highlighter, LoadedConfig, default_config_text};
use crate::style::Styles;
use crate::theme::Theme;
use farm_core::associate::AssociationTable;
use farm_core::config::{Config, Diagnostic, MenuEntry, Severity};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Diagnostics listed in a message box before the rest are summarised.
const MAX_LISTED: usize = 8;

/// The applied config and what is derived from it.
#[derive(Debug, Clone, Default)]
pub(super) struct ConfigState {
    /// The settings in effect.
    pub(super) config: Config,
    /// Date column format.
    pub(super) date: DateFormat,
    /// Name colours.
    pub(super) highlight: Highlighter,
    /// The panels-screen keymap: built-in preset plus `[keys]`.
    pub(super) keymap: Keymap,
    /// The built-in editor keymap: built-in chords plus `[editor_keys]`.
    pub(super) editor_keymap: EditorKeymap,
    /// The built-in viewer keymap: built-in chords plus `[viewer_keys]`.
    pub(super) viewer_keymap: ViewerKeymap,
    /// The config file (existing or to be created).
    path: Option<PathBuf>,
    /// Whether a config has been applied yet (startup is the first time).
    applied: bool,
    /// The editor was started on the config file; reload when it returns.
    reload_pending: bool,
}

impl App {
    /// Applies `loaded` and shows its diagnostics, if any, in a message
    /// box.
    ///
    /// The first call (at startup) applies everything but the theme, which
    /// [`AppConfig::theme`](super::AppConfig::theme) already carries with
    /// `--theme` and `$FARM_THEME` taking precedence. Later calls (reloads)
    /// change the theme, the panel defaults and the queue mode only where
    /// the config's value changed, so runtime toggles survive a reload
    /// that does not touch them.
    pub fn apply_config(&mut self, loaded: LoadedConfig) {
        let LoadedConfig {
            config,
            diagnostics,
            path,
        } = loaded;
        let first = !self.settings.applied;
        let old = std::mem::take(&mut self.settings.config);
        let new = config;
        if !first
            && new.ui.theme != old.ui.theme
            && let Some(index) = Theme::index_of(&new.ui.theme)
        {
            self.styles = Styles::new(index, self.color);
        }
        for panel in &mut self.panels {
            if first || new.ui.show_hidden != old.ui.show_hidden {
                panel.set_show_hidden(new.ui.show_hidden);
            }
            if first || new.ui.default_view != old.ui.default_view {
                panel.view_mode = new.ui.default_view;
            }
            if first || new.ui.default_sort != old.ui.default_sort {
                panel.set_sort(new.ui.default_sort);
            }
        }
        if first || new.jobs.serial != old.jobs.serial {
            self.serial = new.jobs.serial;
            self.jobs.set_serial(self.serial);
        }
        if first && new.ui.quick_view_on_start && self.quick_view.is_none() {
            self.toggle_quick_view();
        }
        let mut associations = AssociationTable::new();
        for rule in &new.associations {
            associations.add_rule(rule.mask.clone(), rule.association.clone());
        }
        self.associations = associations;
        self.safety.guard =
            farm_core::protect::Guard::new(&new.safety.protect, self.home.as_deref());
        self.settings.date = DateFormat::new(&new.ui.date_format);
        self.settings.highlight = Highlighter::new(&new.highlight, self.color);
        self.settings.keymap = Keymap::new(new.ui.keymap, &new.keys);
        self.settings.editor_keymap = EditorKeymap::new(&new.editor_keys);
        self.settings.viewer_keymap = ViewerKeymap::new(&new.viewer_keys);
        self.settings.config = new;
        self.settings.path = path;
        self.settings.applied = true;
        self.dirty = true;
        if !diagnostics.is_empty() {
            self.show_diagnostics(&diagnostics, "Settings with errors use their defaults.");
        }
    }

    /// The date column format in effect.
    pub fn date_format(&self) -> &DateFormat {
        &self.settings.date
    }

    /// Name colours from the config.
    pub fn highlighter(&self) -> &Highlighter {
        &self.settings.highlight
    }

    /// Whether removing files asks first: `permanent` for delete, else
    /// for trash.
    pub(super) fn confirms_removal(&self, permanent: bool) -> bool {
        let ui = &self.settings.config.ui;
        if permanent {
            ui.confirm_delete
        } else {
            ui.confirm_trash
        }
    }

    fn show_diagnostics(&mut self, diagnostics: &[Diagnostic], note: &str) {
        let error = diagnostics.iter().any(|d| d.severity == Severity::Error);
        let mut lines = Vec::with_capacity(MAX_LISTED + 3);
        if let Some(path) = &self.settings.path {
            lines.push(path.display().to_string());
        }
        lines.extend(
            diagnostics
                .iter()
                .take(MAX_LISTED)
                .map(Diagnostic::to_string),
        );
        if diagnostics.len() > MAX_LISTED {
            lines.push(format!(
                "… and {} more (farm --check-config lists all)",
                diagnostics.len() - MAX_LISTED
            ));
        }
        if error {
            lines.push(note.to_owned());
        }
        self.push_prompt(Dialog::Message(Message {
            title: "Configuration".into(),
            lines,
            error,
        }));
    }

    /// F9 > Edit config: opens the config file in the editor, creating it
    /// from the commented default first if needed; the file is reloaded
    /// when the editor exits.
    pub(super) fn edit_config(&mut self, fx: &mut Vec<Effect>) {
        let Some(path) = self.settings.path.clone() else {
            self.error_box(
                "Edit config",
                "No location for a config file: set FARM_CONFIG or HOME.".into(),
            );
            return;
        };
        if let Err(err) = create_default(&path) {
            self.error_box("Edit config", format!("{}: {err}", path.display()));
            return;
        }
        self.settings.reload_pending = true;
        fx.push(Effect::Edit {
            path,
            cwd: self.active_panel().host_dir().to_path_buf(),
        });
    }

    /// Reloads the config file if the editor was started on it. A file with
    /// errors is reported and the previous settings stay in effect.
    pub(super) fn reload_config_if_pending(&mut self) {
        if !std::mem::take(&mut self.settings.reload_pending) {
            return;
        }
        let Some(path) = self.settings.path.clone() else {
            return;
        };
        let loaded = LoadedConfig::from_file(path);
        if loaded.has_errors() {
            self.show_diagnostics(
                &loaded.diagnostics,
                "The previous configuration is still in effect.",
            );
            return;
        }
        self.apply_config(loaded);
        self.info("Configuration reloaded");
    }

    /// F2: the user menu from the config.
    pub(super) fn user_menu(&mut self) {
        let entries = self.settings.config.menu.clone();
        if entries.is_empty() {
            self.dialog = Some(Dialog::Message(Message {
                title: "User menu".into(),
                lines: vec![
                    "The user menu is empty.".into(),
                    "Add [[menu]] entries with F9 > Edit config.".into(),
                ],
                error: false,
            }));
            return;
        }
        let items = entries
            .iter()
            .map(|e| (e.label.clone(), e.key.map(String::from).unwrap_or_default()))
            .collect();
        self.dialog = Some(Dialog::Menu(Menu {
            kind: MenuKind::User(entries),
            title: "User menu".into(),
            items,
            cursor: 0,
        }));
    }

    /// Runs a user-menu entry, asking first if it says so.
    pub(super) fn run_user_entry(&mut self, entry: &MenuEntry, fx: &mut Vec<Effect>) {
        let cmd = match self.expand_command(&entry.command, None) {
            Ok(cmd) => cmd,
            Err(err) => {
                self.error_box("User menu", format!("{}: {err}", entry.label));
                return;
            }
        };
        let cwd = self.active_panel().host_dir().to_path_buf();
        if entry.confirm {
            self.dialog = Some(Dialog::Confirm(Confirm {
                kind: ConfirmKind::RunCommand {
                    cmd: cmd.clone(),
                    cwd,
                },
                title: "User menu".into(),
                lines: vec![format!("Run \"{}\"?", entry.label), cmd],
                buttons: vec!["Run".into(), "Cancel".into()],
                focus: 0,
                danger: false,
            }));
        } else {
            fx.push(Effect::RunShell { cmd, cwd });
        }
    }

    /// Expands the placeholders of a command for the active panel. With
    /// `opened`, it is an association command for that file, which is
    /// appended when the command names no placeholder.
    pub(super) fn expand_command(
        &self,
        template: &str,
        opened: Option<&Path>,
    ) -> Result<String, ExpandError> {
        let panel = self.active_panel();
        let (cursor, targets) = match opened {
            Some(file) => (Some(file.to_path_buf()), vec![file.to_path_buf()]),
            None => (
                panel
                    .cursor_entry()
                    .filter(|e| !e.is_parent)
                    .map(|e| e.path.clone()),
                panel.targets(),
            ),
        };
        let ctx = CommandContext {
            cursor: cursor.as_deref(),
            targets: &targets,
            dir: panel.host_dir(),
            other: self.panels[1 - self.active].host_dir(),
        };
        if opened.is_some() {
            expand_association(template, &ctx)
        } else {
            expand(template, &ctx)
        }
    }
}

/// Creates `path` (and its directory) with the default config unless it
/// already exists. A file left half-written by a failed write is removed.
fn create_default(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(err) => return Err(err),
    };
    let written = file
        .write_all(default_config_text().as_bytes())
        .and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}
