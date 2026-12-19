//! Walks the parsed TOML document, filling a [`Config`] and collecting
//! [`Diagnostic`]s with source positions.

use super::rules;
use super::values;
use super::{
    Config, Diagnostic, JobsConfig, KeyBinding, KeyChord, KeymapPreset, Parsed, Severity, UiConfig,
    action, default_bindings, editor_action, editor_default_bindings, terminal_limit,
    viewer_action, viewer_default_bindings,
};
use std::ops::Range;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

/// A TOML value with its source span.
pub(super) type Value<'i> = Spanned<DeValue<'i>>;

/// Diagnostic sink that turns byte spans into line/column positions.
pub(super) struct Ctx<'t> {
    text: &'t str,
    diagnostics: Vec<Diagnostic>,
}

impl Ctx<'_> {
    fn position(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.text.len());
        let before = &self.text.as_bytes()[..offset];
        let line_start = before
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
        let column = self
            .text
            .get(line_start..offset)
            .map_or(offset - line_start, |s| s.chars().count());
        (line, column + 1)
    }

    fn push(&mut self, severity: Severity, span: Option<Range<usize>>, message: String) {
        let position = span.map(|s| self.position(s.start));
        self.diagnostics.push(Diagnostic {
            severity,
            position,
            message,
        });
    }

    /// Records an error at `span`.
    pub(super) fn error(&mut self, span: Range<usize>, message: impl Into<String>) {
        self.push(Severity::Error, Some(span), message.into());
    }

    /// Records a warning at `span`.
    pub(super) fn warn(&mut self, span: Range<usize>, message: impl Into<String>) {
        self.push(Severity::Warning, Some(span), message.into());
    }

    /// Warns about a key `section` does not know.
    pub(super) fn unknown(&mut self, key: &Spanned<std::borrow::Cow<'_, str>>, section: &str) {
        self.warn(
            key.span(),
            format!("unknown key `{}` in {section}", key.get_ref()),
        );
    }

    /// The string in `value`, or an error naming `key`.
    pub(super) fn string<'v>(&mut self, key: &str, value: &'v Value<'_>) -> Option<&'v str> {
        let found = value.get_ref();
        if found.as_str().is_none() {
            let kind = found.type_str();
            self.error(
                value.span(),
                format!("`{key}` must be a string, not {kind}"),
            );
        }
        found.as_str()
    }

    /// The boolean in `value`, or an error naming `key`.
    pub(super) fn boolean(&mut self, key: &str, value: &Value<'_>) -> Option<bool> {
        let found = value.get_ref();
        if found.as_bool().is_none() {
            let kind = found.type_str();
            self.error(
                value.span(),
                format!("`{key}` must be true or false, not {kind}"),
            );
        }
        found.as_bool()
    }

    /// Stores the boolean in `value` into `slot` if it is one.
    fn set_bool(&mut self, key: &str, value: &Value<'_>, slot: &mut bool) {
        if let Some(b) = self.boolean(key, value) {
            *slot = b;
        }
    }

    /// The table in `value`, or an error naming section `name`.
    fn table<'v, 'i>(&mut self, name: &str, value: &'v Value<'i>) -> Option<&'v DeTable<'i>> {
        let found = value.get_ref();
        if found.as_table().is_none() {
            let kind = found.type_str();
            self.error(
                value.span(),
                format!("`{name}` must be a table ([{name}]), not {kind}"),
            );
        }
        found.as_table()
    }
}

pub(super) fn parse(text: &str, themes: &[&str]) -> Parsed {
    let mut ctx = Ctx {
        text,
        diagnostics: Vec::new(),
    };
    let (doc, errors) = DeTable::parse_recoverable(text);
    if !errors.is_empty() {
        for err in errors {
            ctx.push(Severity::Error, err.span(), err.message().trim().to_owned());
        }
        return Parsed {
            config: Config::default(),
            diagnostics: ctx.diagnostics,
        };
    }
    let mut config = Config::default();
    for (key, value) in doc.get_ref().iter() {
        let name: &str = key.get_ref();
        match name {
            "ui" => {
                if let Some(t) = ctx.table(name, value) {
                    ui(&mut ctx, t, &mut config.ui, themes);
                }
            }
            "jobs" => {
                if let Some(t) = ctx.table(name, value) {
                    jobs(&mut ctx, t, &mut config.jobs);
                }
            }
            "viewer" => {
                if let Some(t) = ctx.table(name, value) {
                    super::media::viewer(&mut ctx, t, &mut config.viewer);
                }
            }
            "preview" => {
                if let Some(t) = ctx.table(name, value) {
                    super::media::preview(&mut ctx, t, &mut config.preview);
                }
            }
            "safety" => {
                if let Some(t) = ctx.table(name, value) {
                    super::safety::safety(&mut ctx, t, &mut config.safety);
                }
            }
            "panel" => {
                if let Some(t) = ctx.table(name, value) {
                    super::media::panel(&mut ctx, t, &mut config.panel);
                }
            }
            "keys" => {
                if let Some(t) = ctx.table(name, value) {
                    config.keys = bindings(
                        &mut ctx,
                        t,
                        action,
                        &default_bindings(),
                        "farm --print-default-config",
                    );
                }
            }
            "editor_keys" => {
                if let Some(t) = ctx.table(name, value) {
                    config.editor_keys = bindings(
                        &mut ctx,
                        t,
                        editor_action,
                        &editor_default_bindings(),
                        "farm --print-default-config",
                    );
                }
            }
            "viewer_keys" => {
                if let Some(t) = ctx.table(name, value) {
                    config.viewer_keys = bindings(
                        &mut ctx,
                        t,
                        viewer_action,
                        &viewer_default_bindings(),
                        "farm --print-default-config",
                    );
                }
            }
            "associations" => {
                config.associations = rules::entries(&mut ctx, name, value)
                    .into_iter()
                    .filter_map(|(span, t)| rules::association(&mut ctx, span, t))
                    .collect();
            }
            "highlight" => {
                config.highlight = rules::entries(&mut ctx, name, value)
                    .into_iter()
                    .filter_map(|(span, t)| rules::highlight(&mut ctx, span, t))
                    .collect();
            }
            "menu" => config.menu = rules::menu(&mut ctx, value),
            _ => ctx.warn(key.span(), format!("unknown section `{name}`")),
        }
    }
    ctx.diagnostics
        .sort_by_key(|d| d.position.unwrap_or((usize::MAX, usize::MAX)));
    Parsed {
        config,
        diagnostics: ctx.diagnostics,
    }
}

fn ui(ctx: &mut Ctx<'_>, table: &DeTable<'_>, ui: &mut UiConfig, themes: &[&str]) {
    for (key, value) in table.iter() {
        let name: &str = key.get_ref();
        match name {
            "theme" => {
                if let Some(text) = ctx.string(name, value) {
                    match values::theme(text, themes) {
                        Some(theme) => ui.theme = theme.to_owned(),
                        None => ctx.error(
                            value.span(),
                            format!("unknown theme `{text}`; available: {}", themes.join(", ")),
                        ),
                    }
                }
            }
            "date_format" => {
                if let Some(text) = ctx.string(name, value) {
                    match values::validate_date_format(text) {
                        Ok(()) => ui.date_format = text.to_owned(),
                        Err(err) => ctx.error(value.span(), err),
                    }
                }
            }
            "default_view" => {
                if let Some(text) = ctx.string(name, value) {
                    match values::view_mode(text) {
                        Some(mode) => ui.default_view = mode,
                        None => ctx.error(
                            value.span(),
                            format!("unknown view `{text}`; use brief, full, wide or detailed"),
                        ),
                    }
                }
            }
            "default_sort" => {
                if let Some(text) = ctx.string(name, value) {
                    match values::sort_key(text) {
                        Some(key) => ui.default_sort.key = key,
                        None => ctx.error(
                            value.span(),
                            format!(
                                "unknown sort `{text}`; use name, extension, modified, size or unsorted"
                            ),
                        ),
                    }
                }
            }
            "sort_reverse" => ctx.set_bool(name, value, &mut ui.default_sort.reverse),
            "show_hidden" => ctx.set_bool(name, value, &mut ui.show_hidden),
            "confirm_delete" => ctx.set_bool(name, value, &mut ui.confirm_delete),
            "confirm_trash" => ctx.set_bool(name, value, &mut ui.confirm_trash),
            "quick_view_on_start" => ctx.set_bool(name, value, &mut ui.quick_view_on_start),
            "keymap" => {
                if let Some(text) = ctx.string(name, value) {
                    match KeymapPreset::from_name(text) {
                        Some(preset) => ui.keymap = preset,
                        None => ctx.error(
                            value.span(),
                            format!("unknown keymap `{text}`; use far or vim"),
                        ),
                    }
                }
            }
            _ => ctx.unknown(key, "[ui]"),
        }
    }
}

fn jobs(ctx: &mut Ctx<'_>, table: &DeTable<'_>, jobs: &mut JobsConfig) {
    for (key, value) in table.iter() {
        match &**key.get_ref() {
            "serial" => ctx.set_bool("serial", value, &mut jobs.serial),
            _ => ctx.unknown(key, "[jobs]"),
        }
    }
}

/// The bindings of a `[keys]`-style table; `find` names the valid actions
/// and `defaults` are the built-in chords `none` can remove.
fn bindings(
    ctx: &mut Ctx<'_>,
    table: &DeTable<'_>,
    find: fn(&str) -> Option<&'static str>,
    defaults: &[(KeyChord, &'static str)],
    list_hint: &str,
) -> Vec<KeyBinding> {
    let mut out: Vec<KeyBinding> = Vec::new();
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by_key(|(key, _)| key.span().start);
    for (key, value) in entries {
        let chord = match KeyChord::parse(key.get_ref()) {
            Ok(chord) => chord,
            Err(err) => {
                ctx.error(key.span(), err);
                continue;
            }
        };
        let Some(name) = ctx.string(key.get_ref(), value) else {
            continue;
        };
        let Some(action) = find(name) else {
            ctx.error(
                value.span(),
                format!("unknown action `{name}`; the action list is in `{list_hint}`"),
            );
            continue;
        };
        if let Some(i) = out.iter().position(|b| b.chord == chord) {
            ctx.warn(
                key.span(),
                format!(
                    "`{}` binds {chord} again; this later entry wins",
                    key.get_ref()
                ),
            );
            out.remove(i);
        }
        if action == "none" && !defaults.iter().any(|(c, _)| *c == chord) {
            ctx.warn(
                value.span(),
                format!("{chord} has no default binding; \"none\" removes nothing"),
            );
        }
        if action != "none"
            && let Some(limit) = terminal_limit(&chord)
        {
            ctx.warn(
                key.span(),
                format!(
                    "{chord} {limit} in terminals without the kitty keyboard protocol; bind another key too"
                ),
            );
        }
        out.push(KeyBinding { chord, action });
    }
    out
}
