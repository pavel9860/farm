//! `[safety]`: protected folders and checkpoint settings.

use super::media::parse_size;
use super::sections::{Ctx, Value};
use toml::de::DeTable;

/// Files below this size are copied into a checkpoint; larger files are
/// hard-linked (a link shares the data, so it survives deletion but not
/// an in-place rewrite).
pub const DEFAULT_COPY_BELOW: u64 = 1 << 20;

/// How many checkpoints of one folder are kept.
pub const DEFAULT_KEEP: usize = 5;

/// `[safety]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyConfig {
    /// Folders farm refuses to delete, trash or move away, and everything
    /// below them. `~` stands for the home folder.
    pub protect: Vec<String>,
    /// Where checkpoints are stored; empty means farm's data folder.
    pub checkpoint_dir: String,
    /// Checkpoints kept per folder.
    pub checkpoints_keep: usize,
    /// Files below this many bytes are copied into a checkpoint.
    pub checkpoint_copy_below: u64,
    /// Names a checkpoint skips wherever they occur.
    pub checkpoint_ignore: Vec<String>,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        SafetyConfig {
            protect: Vec::new(),
            checkpoint_dir: String::new(),
            checkpoints_keep: DEFAULT_KEEP,
            checkpoint_copy_below: DEFAULT_COPY_BELOW,
            checkpoint_ignore: vec!["target".into(), "node_modules".into()],
        }
    }
}

fn strings(ctx: &mut Ctx<'_>, key: &str, value: &Value<'_>) -> Option<Vec<String>> {
    let Some(items) = value.get_ref().as_array() else {
        ctx.error(value.span(), format!("`{key}` must be a list of strings"));
        return None;
    };
    let mut out = Vec::new();
    for item in items.iter() {
        match item.get_ref().as_str() {
            Some(s) if !s.trim().is_empty() => out.push(s.trim().to_owned()),
            _ => {
                ctx.error(item.span(), format!("`{key}` must hold non-empty strings"));
                return None;
            }
        }
    }
    Some(out)
}

pub(super) fn safety(ctx: &mut Ctx<'_>, table: &DeTable<'_>, safety: &mut SafetyConfig) {
    for (key, value) in table.iter() {
        let name: &str = key.get_ref();
        match name {
            "protect" => {
                if let Some(list) = strings(ctx, name, value) {
                    safety.protect = list;
                }
            }
            "checkpoint_dir" => {
                if let Some(s) = ctx.string(name, value) {
                    safety.checkpoint_dir = s.trim().to_owned();
                }
            }
            "checkpoints_keep" => match value.get_ref().as_integer() {
                Some(n) => match usize::from_str_radix(n.as_str(), n.radix()) {
                    Ok(n) if n >= 1 => safety.checkpoints_keep = n,
                    _ => ctx.error(value.span(), "`checkpoints_keep` must be 1 or more"),
                },
                None => ctx.error(value.span(), "`checkpoints_keep` must be a whole number"),
            },
            "checkpoint_copy_below" => {
                let found = value.get_ref();
                let parsed = if let Some(n) = found.as_integer() {
                    u64::from_str_radix(n.as_str(), n.radix()).ok()
                } else {
                    found.as_str().and_then(parse_size)
                };
                match parsed {
                    Some(n) => safety.checkpoint_copy_below = n,
                    None => ctx.error(
                        value.span(),
                        "`checkpoint_copy_below` must be a size in bytes, or a string like \"1M\"",
                    ),
                }
            }
            "checkpoint_ignore" => {
                if let Some(list) = strings(ctx, name, value) {
                    safety.checkpoint_ignore = list;
                }
            }
            _ => ctx.unknown(key, "[safety]"),
        }
    }
}
