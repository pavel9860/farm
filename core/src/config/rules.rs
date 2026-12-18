//! The array sections: `[[associations]]`, `[[highlight]]`, `[[menu]]`.
//!
//! A rule whose required field is missing or invalid is dropped with an
//! error; an invalid optional field is ignored with an error.

use super::sections::{Ctx, Value};
use super::values;
use super::{AssociationRule, HighlightRule, MenuEntry};
use crate::associate::Association;
use crate::glob::Mask;
use std::ops::Range;
use toml::de::DeTable;

/// The tables of array section `name`, each with its span.
pub(super) fn entries<'v, 'i>(
    ctx: &mut Ctx<'_>,
    name: &str,
    value: &'v Value<'i>,
) -> Vec<(Range<usize>, &'v DeTable<'i>)> {
    let Some(items) = value.get_ref().as_array() else {
        let kind = value.get_ref().type_str();
        ctx.error(
            value.span(),
            format!("`{name}` must be an array of tables ([[{name}]]), not {kind}"),
        );
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item.get_ref().as_table() {
            Some(t) => Some((item.span(), t)),
            None => {
                let kind = item.get_ref().type_str();
                ctx.error(
                    item.span(),
                    format!("each `{name}` entry must be a table, not {kind}"),
                );
                None
            }
        })
        .collect()
}

/// A shell command template: non-empty and on one line.
fn command(ctx: &mut Ctx<'_>, key: &str, value: &Value<'_>) -> Option<String> {
    let text = ctx.string(key, value)?;
    if text.trim().is_empty() {
        ctx.error(value.span(), format!("`{key}` is empty"));
        return None;
    }
    if text.chars().any(|c| c.is_control() && c != '\t') {
        ctx.error(
            value.span(),
            format!("`{key}` must be a single line without control characters"),
        );
        return None;
    }
    Some(text.to_owned())
}

fn mask(ctx: &mut Ctx<'_>, value: &Value<'_>) -> Option<Mask> {
    let text = ctx.string("mask", value)?;
    match Mask::new(text) {
        Ok(mask) => Some(mask),
        Err(err) => {
            ctx.error(value.span(), format!("mask `{text}`: {err}"));
            None
        }
    }
}

fn missing(ctx: &mut Ctx<'_>, span: Range<usize>, section: &str, key: &str) {
    ctx.error(span, format!("[[{section}]] entry has no `{key}`; ignored"));
}

/// One `[[associations]]` entry: `mask` and `action`, where the action is
/// `"view"`, `"system"` or `{ command = "..." }`.
pub(super) fn association(
    ctx: &mut Ctx<'_>,
    span: Range<usize>,
    table: &DeTable<'_>,
) -> Option<AssociationRule> {
    let mut rule_mask = None;
    let mut action = None;
    let mut bad = false;
    for (key, value) in table.iter() {
        match &**key.get_ref() {
            "mask" => {
                rule_mask = mask(ctx, value);
                bad |= rule_mask.is_none();
            }
            "action" => {
                action = association_action(ctx, value);
                bad |= action.is_none();
            }
            _ => ctx.unknown(key, "[[associations]]"),
        }
    }
    if bad {
        return None;
    }
    match (rule_mask, action) {
        (Some(mask), Some(association)) => Some(AssociationRule { mask, association }),
        (None, _) => {
            missing(ctx, span, "associations", "mask");
            None
        }
        (_, None) => {
            missing(ctx, span, "associations", "action");
            None
        }
    }
}

fn association_action(ctx: &mut Ctx<'_>, value: &Value<'_>) -> Option<Association> {
    let found = value.get_ref();
    if let Some(text) = found.as_str() {
        return match text.to_ascii_lowercase().as_str() {
            "view" => Some(Association::InternalViewer),
            "system" => Some(Association::SystemDefault),
            _ => {
                ctx.error(
                    value.span(),
                    format!(
                        "unknown action `{text}`; use \"view\", \"system\" or {{ command = \"...\" }}"
                    ),
                );
                None
            }
        };
    }
    let Some(table) = found.as_table() else {
        let kind = found.type_str();
        ctx.error(
            value.span(),
            format!("`action` must be a string or {{ command = \"...\" }}, not {kind}"),
        );
        return None;
    };
    let mut cmd = None;
    for (key, inner) in table.iter() {
        match &**key.get_ref() {
            "command" => cmd = command(ctx, "command", inner).map(Association::ExternalCommand),
            _ => ctx.unknown(key, "association action"),
        }
    }
    if cmd.is_none() && !table.contains_key("command") {
        ctx.error(value.span(), "association action has no `command`");
    }
    cmd
}

/// One `[[highlight]]` entry: `mask`, optional `fg` and `bold`.
pub(super) fn highlight(
    ctx: &mut Ctx<'_>,
    span: Range<usize>,
    table: &DeTable<'_>,
) -> Option<HighlightRule> {
    let mut rule_mask = None;
    let mut has_mask = false;
    let mut fg = None;
    let mut bold = false;
    for (key, value) in table.iter() {
        match &**key.get_ref() {
            "mask" => {
                has_mask = true;
                rule_mask = mask(ctx, value);
            }
            "fg" => {
                if let Some(text) = ctx.string("fg", value) {
                    fg = values::color(text);
                    if fg.is_none() {
                        ctx.error(
                            value.span(),
                            format!(
                                "unknown colour `{text}`; use \"#rrggbb\" or a name like \"yellow\" or \"bright-blue\""
                            ),
                        );
                    }
                }
            }
            "bold" => {
                if let Some(b) = ctx.boolean("bold", value) {
                    bold = b;
                }
            }
            _ => ctx.unknown(key, "[[highlight]]"),
        }
    }
    if !has_mask {
        missing(ctx, span.clone(), "highlight", "mask");
    }
    let mask = rule_mask?;
    if fg.is_none() && !bold {
        if !table.contains_key("fg") {
            ctx.warn(span, "[[highlight]] entry sets neither `fg` nor `bold`");
        }
        return None;
    }
    Some(HighlightRule { mask, fg, bold })
}

/// All `[[menu]]` entries. A duplicate hotkey is a warning; the first
/// entry keeps it.
pub(super) fn menu(ctx: &mut Ctx<'_>, value: &Value<'_>) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = Vec::new();
    for (span, table) in entries(ctx, "menu", value) {
        let Some(mut entry) = menu_entry(ctx, span.clone(), table) else {
            continue;
        };
        if let Some(k) = entry.key
            && out.iter().any(|e| e.key == Some(k))
        {
            ctx.warn(
                span,
                format!("menu key `{k}` is already used by an earlier entry"),
            );
            entry.key = None;
        }
        out.push(entry);
    }
    out
}

fn menu_entry(ctx: &mut Ctx<'_>, span: Range<usize>, table: &DeTable<'_>) -> Option<MenuEntry> {
    let mut key = None;
    let mut label = None;
    let mut cmd = None;
    let mut has_command = false;
    let mut confirm = false;
    for (k, value) in table.iter() {
        match &**k.get_ref() {
            "key" => {
                if let Some(text) = ctx.string("key", value) {
                    key = menu_key(text);
                    if key.is_none() {
                        ctx.error(value.span(), "menu `key` must be one visible character");
                    }
                }
            }
            "label" => {
                if let Some(text) = ctx.string("label", value) {
                    if text.chars().any(char::is_control) {
                        ctx.error(value.span(), "menu `label` contains a control character");
                    } else if !text.trim().is_empty() {
                        label = Some(text.trim().to_owned());
                    }
                }
            }
            "command" => {
                has_command = true;
                cmd = command(ctx, "command", value);
            }
            "confirm" => {
                if let Some(b) = ctx.boolean("confirm", value) {
                    confirm = b;
                }
            }
            _ => ctx.unknown(k, "[[menu]]"),
        }
    }
    if !has_command {
        missing(ctx, span, "menu", "command");
    }
    let command = cmd?;
    Some(MenuEntry {
        key,
        label: label.unwrap_or_else(|| command.clone()),
        command,
        confirm,
    })
}

fn menu_key(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() && !c.is_whitespace() => {
            Some(c.to_lowercase().next().unwrap_or(c))
        }
        _ => None,
    }
}
