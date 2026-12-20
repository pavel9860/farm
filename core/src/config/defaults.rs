//! The built-in key bindings of the panels screen and the chords that
//! terminals without the kitty keyboard protocol cannot deliver.

use super::{Key, KeyChord};

/// Which built-in keymap the panels screen starts from (`ui.keymap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeymapPreset {
    /// Far Manager keys only.
    #[default]
    Far,
    /// Far keys plus vim-style navigation on an empty command line.
    Vim,
}

impl KeymapPreset {
    /// The preset named `name` (`far` or `vim`, any case).
    pub fn from_name(name: &str) -> Option<KeymapPreset> {
        match name.trim().to_ascii_lowercase().as_str() {
            "far" => Some(KeymapPreset::Far),
            "vim" => Some(KeymapPreset::Vim),
            _ => None,
        }
    }
}

/// The Far keymap of the panels screen: chord (as `[keys]` writes it) and
/// action. Several chords may share an action. Gray `+`, `-` and `*` on
/// an empty command line (select, deselect, invert) are not chords and are
/// not listed.
pub const DEFAULT_KEYS: &[(&str, &str)] = &[
    ("F1", "help"),
    ("F2", "user_menu"),
    ("F3", "view"),
    ("F4", "edit"),
    ("shift+F4", "edit_external"),
    ("F5", "copy"),
    ("shift+F5", "copy_here"),
    ("F6", "move"),
    ("shift+F6", "rename"),
    ("F7", "mkdir"),
    ("alt+F7", "find"),
    ("F8", "trash"),
    ("shift+F8", "delete"),
    ("shift+delete", "delete"),
    ("F9", "options"),
    ("F10", "quit"),
    ("shift+F10", "quit"),
    ("shift+F9", "options"),
    ("backspace", "go_parent"),
    ("F12", "jobs"),
    ("alt+F8", "command_history"),
    ("alt+F12", "folder_history"),
    ("ctrl+r", "refresh"),
    ("tab", "switch_panel"),
    ("ctrl+u", "swap_panels"),
    ("ctrl+p", "toggle_inactive"),
    ("alt+enter", "fullscreen"),
    ("ctrl+f", "fullscreen"),
    ("ctrl+q", "quick_view"),
    ("ctrl+o", "user_screen"),
    ("ctrl+h", "toggle_hidden"),
    ("ctrl+1", "view_brief"),
    ("ctrl+2", "view_full"),
    ("ctrl+3", "view_wide"),
    ("ctrl+4", "view_detailed"),
    ("ctrl+F3", "sort_name"),
    ("ctrl+F4", "sort_extension"),
    ("ctrl+F5", "sort_modified"),
    ("ctrl+F6", "sort_size"),
    ("ctrl+F7", "unsorted"),
    ("up", "cursor_up"),
    ("down", "cursor_down"),
    ("left", "cursor_left"),
    ("right", "cursor_right"),
    ("pageup", "page_up"),
    ("pagedown", "page_down"),
    ("home", "cursor_home"),
    ("end", "cursor_end"),
    ("enter", "open"),
    ("ctrl+pagedown", "enter_dir"),
    ("ctrl+pageup", "go_parent"),
    ("ctrl+\\", "go_root"),
    ("insert", "select"),
    ("shift+down", "select"),
    ("shift+up", "select_up"),
    ("esc", "cancel"),
    ("ctrl+enter", "insert_name"),
    ("ctrl+j", "insert_name"),
    ("ctrl+[", "insert_left_path"),
    ("alt+[", "insert_left_path"),
    ("ctrl+]", "insert_right_path"),
    ("ctrl+5", "insert_right_path"),
    ("alt+]", "insert_right_path"),
    ("ctrl+e", "history_prev"),
    ("alt+up", "history_prev"),
    ("ctrl+x", "history_next"),
    ("alt+down", "history_next"),
    ("ctrl+w", "delete_word"),
    ("ctrl+b", "bookmarks"),
    ("ctrl+g", "jump"),
    ("alt+F10", "tree"),
    ("ctrl+z", "undo"),
    ("ctrl+m", "multi_rename"),
    ("ctrl+shift+m", "editor_rename"),
    ("ctrl+a", "attributes"),
    ("alt+F6", "link"),
    ("ctrl+F9", "compare"),
    ("ctrl+F10", "checkpoint"),
    ("ctrl+F11", "changes"),
    ("alt+F3", "diff"),
    ("shift+F1", "archive_add"),
    ("shift+F12", "connect"),
    ("ctrl+shift+0", "set_bookmark_0"),
    ("ctrl+shift+1", "set_bookmark_1"),
    ("ctrl+shift+2", "set_bookmark_2"),
    ("ctrl+shift+3", "set_bookmark_3"),
    ("ctrl+shift+4", "set_bookmark_4"),
    ("ctrl+shift+5", "set_bookmark_5"),
    ("ctrl+shift+6", "set_bookmark_6"),
    ("ctrl+shift+7", "set_bookmark_7"),
    ("ctrl+shift+8", "set_bookmark_8"),
    ("ctrl+shift+9", "set_bookmark_9"),
    ("alt+F1", "drive_left"),
    ("alt+F2", "drive_right"),
];

/// The default keymap as chords, in [`DEFAULT_KEYS`] order.
pub fn default_bindings() -> Vec<(KeyChord, &'static str)> {
    DEFAULT_KEYS
        .iter()
        .filter_map(|(chord, action)| KeyChord::parse(chord).ok().map(|c| (c, *action)))
        .collect()
}

/// Why `chord` does not reach farm in terminals without the kitty
/// keyboard protocol, if it doesn't.
pub fn terminal_limit(chord: &KeyChord) -> Option<&'static str> {
    if !chord.ctrl || chord.alt {
        return None;
    }
    let Key::Char(c) = chord.key else {
        return None;
    };
    if chord.shift && c.is_ascii_alphabetic() {
        return Some("arrives as the same key without shift");
    }
    if chord.shift {
        return None;
    }
    match c {
        'm' => Some("arrives as enter"),
        'i' => Some("arrives as tab"),
        '[' | '3' => Some("arrives as esc"),
        '\\' => Some("arrives as ctrl+4"),
        ']' => Some("arrives as ctrl+5"),
        '/' => Some("arrives as ctrl+7"),
        '8' => Some("arrives as backspace"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::action;
    use super::*;

    #[test]
    fn defaults_parse_and_name_known_actions() {
        for (chord, name) in DEFAULT_KEYS {
            assert!(KeyChord::parse(chord).is_ok(), "{chord}");
            assert_eq!(action(name), Some(*name), "{name}");
        }
        assert_eq!(default_bindings().len(), DEFAULT_KEYS.len());
        let mut chords: Vec<_> = default_bindings().into_iter().map(|(c, _)| c).collect();
        let before = chords.len();
        chords.sort_by_key(ToString::to_string);
        chords.dedup();
        assert_eq!(chords.len(), before, "a chord is bound twice");
    }

    #[test]
    fn legacy_terminal_chords_are_flagged() {
        let limit = |s: &str| terminal_limit(&KeyChord::parse(s).unwrap());
        assert_eq!(limit("ctrl+m"), Some("arrives as enter"));
        assert_eq!(limit("ctrl+i"), Some("arrives as tab"));
        assert_eq!(limit("ctrl+["), Some("arrives as esc"));
        assert!(limit("ctrl+shift+m").is_some());
        assert_eq!(limit("ctrl+r"), None);
        assert_eq!(limit("alt+m"), None);
        assert_eq!(limit("ctrl+shift+1"), None);
        assert_eq!(limit("F5"), None);
    }

    #[test]
    fn preset_names() {
        assert_eq!(KeymapPreset::from_name("Vim"), Some(KeymapPreset::Vim));
        assert_eq!(KeymapPreset::from_name("far"), Some(KeymapPreset::Far));
        assert_eq!(KeymapPreset::from_name("emacs"), None);
    }
}
