//! Key chords as written in the `[keys]` section and the names of the
//! actions they can be bound to.

use std::fmt;

/// Every action name a `[keys]` entry may bind, in the order the default
/// config lists them. `none` removes a binding.
pub const ACTIONS: &[&str] = &[
    "none",
    "help",
    "user_menu",
    "view",
    "edit",
    "edit_external",
    "copy",
    "copy_here",
    "move",
    "rename",
    "mkdir",
    "find",
    "trash",
    "delete",
    "options",
    "quit",
    "jobs",
    "command_history",
    "folder_history",
    "edit_config",
    "commands",
    "refresh",
    "switch_panel",
    "swap_panels",
    "toggle_inactive",
    "fullscreen",
    "quick_view",
    "user_screen",
    "toggle_hidden",
    "view_brief",
    "view_full",
    "view_wide",
    "view_detailed",
    "sort_name",
    "sort_extension",
    "sort_modified",
    "sort_size",
    "unsorted",
    "cursor_up",
    "cursor_down",
    "cursor_left",
    "cursor_right",
    "page_up",
    "page_down",
    "cursor_home",
    "cursor_end",
    "open",
    "enter_dir",
    "go_parent",
    "go_root",
    "quick_search",
    "select",
    "select_up",
    "select_mask",
    "deselect_mask",
    "invert_selection",
    "cancel",
    "insert_name",
    "insert_left_path",
    "insert_right_path",
    "history_prev",
    "history_next",
    "delete_word",
    "bookmarks",
    "jump",
    "tree",
    "undo",
    "multi_rename",
    "editor_rename",
    "attributes",
    "link",
    "compare",
    "checkpoint",
    "changes",
    "diff",
    "archive_add",
    "connect",
    "set_bookmark_0",
    "set_bookmark_1",
    "set_bookmark_2",
    "set_bookmark_3",
    "set_bookmark_4",
    "set_bookmark_5",
    "set_bookmark_6",
    "set_bookmark_7",
    "set_bookmark_8",
    "set_bookmark_9",
    "drive_left",
    "drive_right",
];

/// The action name in [`ACTIONS`] equal to `name`, if any.
pub fn action(name: &str) -> Option<&'static str> {
    ACTIONS.iter().copied().find(|a| *a == name)
}

/// A key without modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A character key; letters are stored in lower case.
    Char(char),
    /// Function key F1–F24.
    F(u8),
    /// Enter / Return.
    Enter,
    /// Escape.
    Esc,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
}

/// Names accepted for keys that are not single characters (compared
/// case-insensitively), with the key they mean.
const NAMED: &[(&str, Key)] = &[
    ("enter", Key::Enter),
    ("return", Key::Enter),
    ("esc", Key::Esc),
    ("escape", Key::Esc),
    ("tab", Key::Tab),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("del", Key::Delete),
    ("insert", Key::Insert),
    ("ins", Key::Insert),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pgup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("pgdn", Key::PageDown),
    ("up", Key::Up),
    ("down", Key::Down),
    ("left", Key::Left),
    ("right", Key::Right),
    ("space", Key::Char(' ')),
    ("plus", Key::Char('+')),
    ("minus", Key::Char('-')),
];

/// A key plus modifiers, e.g. `ctrl+r` or `shift+F5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    /// The key.
    pub key: Key,
    /// Ctrl held.
    pub ctrl: bool,
    /// Alt held.
    pub alt: bool,
    /// Shift held.
    pub shift: bool,
}

impl KeyChord {
    /// Parses `ctrl+r`, `Alt+F7`, `shift+del`, `ctrl+plus`, `ctrl++`.
    ///
    /// Modifier and key names are case-insensitive; a letter key is stored
    /// in lower case (Shift must be written to mean Shift). A printable
    /// key without Ctrl or Alt is rejected: such keys type into the
    /// command line.
    pub fn parse(text: &str) -> Result<KeyChord, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty key".into());
        }
        let (mods, key_name) = match text.strip_suffix("++") {
            Some(rest) => (rest, "+"),
            None if text == "+" => ("", "+"),
            None => match text.rsplit_once('+') {
                Some((mods, key)) => (mods, key),
                None => ("", text),
            },
        };
        let mut chord = KeyChord {
            key: parse_key(key_name).ok_or_else(|| format!("unknown key `{key_name}`"))?,
            ctrl: false,
            alt: false,
            shift: false,
        };
        for m in mods.split('+').filter(|_| !mods.is_empty()) {
            let flag = match m.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut chord.ctrl,
                "alt" | "meta" | "option" => &mut chord.alt,
                "shift" => &mut chord.shift,
                "" => return Err(format!("empty modifier in `{text}`")),
                other => return Err(format!("unknown modifier `{other}`")),
            };
            if *flag {
                return Err(format!("modifier repeated in `{text}`"));
            }
            *flag = true;
        }
        if matches!(chord.key, Key::Char(_)) && !chord.ctrl && !chord.alt {
            return Err(format!(
                "`{text}` types a character; bind printable keys with ctrl or alt"
            ));
        }
        Ok(chord)
    }
}

fn parse_key(name: &str) -> Option<Key> {
    let name = name.trim();
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return (!c.is_control()).then(|| Key::Char(c.to_lowercase().next().unwrap_or(c)));
    }
    let lower = name.to_ascii_lowercase();
    if let Some(digits) = lower.strip_prefix('f')
        && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = digits.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(Key::F(n));
    }
    NAMED.iter().find(|(n, _)| *n == lower).map(|(_, key)| *key)
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "ctrl+"),
            (self.alt, "alt+"),
            (self.shift, "shift+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.key {
            Key::Char(' ') => f.write_str("space"),
            Key::Char(c) => write!(f, "{c}"),
            Key::F(n) => write!(f, "F{n}"),
            other => {
                let name = NAMED
                    .iter()
                    .find(|(_, k)| *k == other)
                    .map_or("?", |(n, _)| n);
                f.write_str(name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(key: Key, ctrl: bool, alt: bool, shift: bool) -> KeyChord {
        KeyChord {
            key,
            ctrl,
            alt,
            shift,
        }
    }

    #[test]
    fn parses_modifiers_and_names() {
        assert_eq!(
            KeyChord::parse("ctrl+r"),
            Ok(chord(Key::Char('r'), true, false, false))
        );
        assert_eq!(
            KeyChord::parse("Ctrl+R"),
            Ok(chord(Key::Char('r'), true, false, false))
        );
        assert_eq!(
            KeyChord::parse("F2"),
            Ok(chord(Key::F(2), false, false, false))
        );
        assert_eq!(
            KeyChord::parse("shift+f5"),
            Ok(chord(Key::F(5), false, false, true))
        );
        assert_eq!(
            KeyChord::parse("alt+shift+PgDn"),
            Ok(chord(Key::PageDown, false, true, true))
        );
        assert_eq!(
            KeyChord::parse("ctrl++"),
            Ok(chord(Key::Char('+'), true, false, false))
        );
        assert_eq!(KeyChord::parse("ctrl+plus"), KeyChord::parse("ctrl++"));
        assert_eq!(
            KeyChord::parse("enter"),
            Ok(chord(Key::Enter, false, false, false))
        );
    }

    #[test]
    fn rejects_bad_chords() {
        for bad in [
            "",
            "r",
            "shift+r",
            "+",
            "ctrl+",
            "ctrl+ctrl+r",
            "hyper+r",
            "F0",
            "F25",
            "F02",
            "ctrl+nokey",
            "ctrl++r",
            "space",
        ] {
            assert!(KeyChord::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn display_round_trips() {
        for text in [
            "ctrl+r",
            "alt+F7",
            "shift+delete",
            "ctrl+alt+space",
            "ctrl++",
            "F12",
        ] {
            let parsed = KeyChord::parse(text).unwrap();
            assert_eq!(KeyChord::parse(&parsed.to_string()), Ok(parsed), "{text}");
        }
    }

    #[test]
    fn action_names_are_unique_snake_case() {
        let mut seen = std::collections::HashSet::new();
        for a in ACTIONS {
            assert!(seen.insert(a), "duplicate action {a}");
            assert!(
                a.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            );
        }
        assert_eq!(action("refresh"), Some("refresh"));
        assert_eq!(action("Refresh"), None);
    }
}
