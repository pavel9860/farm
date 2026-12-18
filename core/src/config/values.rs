//! Parsers for individual setting values.

use super::ConfigColor;
use crate::sort::SortKey;
use crate::view::ViewMode;
use chrono::format::{Item, StrftimeItems};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use std::fmt::Write;

/// The date format used when the config sets none: ISO-like and
/// unambiguous in every locale.
pub const DEFAULT_DATE_FORMAT: &str = "%Y-%m-%d %H:%M";

/// Longest accepted date format, in bytes.
const MAX_DATE_FORMAT: usize = 64;

/// Checks a strftime-style date format: every `%` specifier must be one
/// chrono knows, the format must produce text for a sample date, and it
/// must be non-empty, at most 64 bytes and free of control characters.
pub fn validate_date_format(format: &str) -> Result<(), String> {
    if format.is_empty() {
        return Err("date format is empty".into());
    }
    if format.len() > MAX_DATE_FORMAT {
        return Err(format!(
            "date format is longer than {MAX_DATE_FORMAT} bytes"
        ));
    }
    if format.chars().any(char::is_control) {
        return Err("date format contains a control character".into());
    }
    if StrftimeItems::new(format).any(|item| matches!(item, Item::Error)) {
        return Err(format!("invalid strftime specifier in `{format}`"));
    }
    let sample = FixedOffset::east_opt(0)
        .and_then(|tz| {
            NaiveDate::from_ymd_opt(2026, 12, 31)
                .and_then(|d| d.and_hms_opt(23, 59, 59))
                .map(|dt| tz.from_utc_datetime(&dt))
        })
        .ok_or("internal: sample date")?;
    let mut out = String::new();
    write!(out, "{}", sample.format(format))
        .map_err(|_| format!("`{format}` cannot format a date"))?;
    Ok(())
}

/// The theme in `themes` named `name`, ignoring case and reading `_` as `-`.
pub fn theme<'a>(name: &str, themes: &[&'a str]) -> Option<&'a str> {
    let wanted = name.trim().to_ascii_lowercase().replace('_', "-");
    themes.iter().copied().find(|t| *t == wanted)
}

/// A view mode name: `brief`, `full`, `wide` or `detailed`.
pub fn view_mode(name: &str) -> Option<ViewMode> {
    Some(match name.to_ascii_lowercase().as_str() {
        "brief" => ViewMode::Brief,
        "full" => ViewMode::Full,
        "wide" => ViewMode::Wide,
        "detailed" => ViewMode::Detailed,
        _ => return None,
    })
}

/// A sort key name: `name`, `extension`, `modified`, `size` or
/// `unsorted` (also `ext` and `mtime`).
pub fn sort_key(name: &str) -> Option<SortKey> {
    Some(match name.to_ascii_lowercase().as_str() {
        "name" => SortKey::Name,
        "extension" | "ext" => SortKey::Extension,
        "modified" | "mtime" => SortKey::Modified,
        "size" => SortKey::Size,
        "unsorted" => SortKey::Unsorted,
        _ => return None,
    })
}

/// Names of the 16 ANSI colours by index.
const ANSI: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright-black",
    "bright-red",
    "bright-green",
    "bright-yellow",
    "bright-blue",
    "bright-magenta",
    "bright-cyan",
    "bright-white",
];

/// A colour: `#rrggbb` or an ANSI name (`red`, `bright-blue`, `gray`),
/// ignoring case and reading `_` as `-`.
pub fn color(text: &str) -> Option<ConfigColor> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        return Some(ConfigColor::Rgb(channel(0)?, channel(2)?, channel(4)?));
    }
    let name = text.to_ascii_lowercase().replace('_', "-");
    let name = match name.as_str() {
        "gray" | "grey" | "dark-gray" | "dark-grey" => "bright-black",
        other => other,
    };
    ANSI.iter()
        .position(|n| *n == name)
        .and_then(|i| u8::try_from(i).ok())
        .map(ConfigColor::Ansi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_formats() {
        assert_eq!(validate_date_format(DEFAULT_DATE_FORMAT), Ok(()));
        assert_eq!(validate_date_format("%d.%m.%y %H:%M"), Ok(()));
        assert_eq!(validate_date_format("%a %e %b %Y, %I:%M %p %Z"), Ok(()));
        for bad in ["", "%Q", "%", "%Y\n", "%Y%", &"x".repeat(65)] {
            assert!(validate_date_format(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn colors() {
        assert_eq!(color("#ff8000"), Some(ConfigColor::Rgb(255, 128, 0)));
        assert_eq!(color("#FF8000"), Some(ConfigColor::Rgb(255, 128, 0)));
        assert_eq!(color("yellow"), Some(ConfigColor::Ansi(3)));
        assert_eq!(color("Bright_Blue"), Some(ConfigColor::Ansi(12)));
        assert_eq!(color("grey"), Some(ConfigColor::Ansi(8)));
        for bad in ["#fff", "#gggggg", "#ff80001", "purple", "", "#ﬀ8000"] {
            assert_eq!(color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn names() {
        assert_eq!(
            theme("Dark_Umber", &["darcula", "dark-umber"]),
            Some("dark-umber")
        );
        assert_eq!(theme("nope", &["darcula"]), None);
        assert_eq!(view_mode("Detailed"), Some(ViewMode::Detailed));
        assert_eq!(view_mode("tree"), None);
        assert_eq!(sort_key("mtime"), Some(SortKey::Modified));
        assert_eq!(sort_key("date"), None);
    }
}
