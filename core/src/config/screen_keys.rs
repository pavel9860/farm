//! The rebindable commands of the built-in editor (`[editor_keys]`) and
//! viewer (`[viewer_keys]`). Cursor movement, scrolling, Enter, Backspace,
//! Delete, Tab and typing are not commands: they always act as written.

use super::KeyChord;

/// Names `[editor_keys]` accepts as actions, plus `none`.
pub const EDITOR_ACTIONS: &[&str] = &[
    "none",
    "save",
    "quit",
    "undo",
    "redo",
    "delete_line",
    "select_all",
    "copy",
    "cut",
    "paste",
    "toggle_syntax",
    "next_encoding",
    "previous_encoding",
    "trim_whitespace",
    "find",
    "find_next",
    "options",
];

/// The editor's built-in chords and the actions they run.
pub const EDITOR_DEFAULT_KEYS: &[(&str, &str)] = &[
    ("F2", "save"),
    ("ctrl+s", "save"),
    ("esc", "quit"),
    ("F10", "quit"),
    ("ctrl+z", "undo"),
    ("ctrl+r", "redo"),
    ("ctrl+y", "delete_line"),
    ("ctrl+a", "select_all"),
    ("ctrl+c", "copy"),
    ("ctrl+insert", "copy"),
    ("ctrl+x", "cut"),
    ("shift+delete", "cut"),
    ("ctrl+v", "paste"),
    ("shift+insert", "paste"),
    ("F5", "toggle_syntax"),
    ("F8", "next_encoding"),
    ("shift+F8", "previous_encoding"),
    ("ctrl+t", "trim_whitespace"),
    ("F7", "find"),
    ("shift+F7", "find_next"),
    ("F9", "options"),
];

/// Names `[viewer_keys]` accepts as actions, plus `none`.
pub const VIEWER_ACTIONS: &[&str] = &[
    "none",
    "quit",
    "toggle_wrap",
    "toggle_hex",
    "toggle_syntax",
    "follow",
    "find",
    "find_next",
    "find_previous",
];

/// The viewer's built-in chords and the actions they run. A bare `f`
/// also toggles follow mode; printable keys cannot be configured.
pub const VIEWER_DEFAULT_KEYS: &[(&str, &str)] = &[
    ("esc", "quit"),
    ("F3", "quit"),
    ("F10", "quit"),
    ("F2", "toggle_wrap"),
    ("F4", "toggle_hex"),
    ("F5", "toggle_syntax"),
    ("ctrl+f", "follow"),
    ("F7", "find"),
    ("shift+F7", "find_next"),
    ("alt+F7", "find_previous"),
];

/// The entry of [`VIEWER_ACTIONS`] equal to `name`, if any.
pub fn viewer_action(name: &str) -> Option<&'static str> {
    VIEWER_ACTIONS.iter().copied().find(|a| *a == name)
}

/// [`VIEWER_DEFAULT_KEYS`] with the chords parsed.
pub fn viewer_default_bindings() -> Vec<(KeyChord, &'static str)> {
    parsed(VIEWER_DEFAULT_KEYS)
}

fn parsed(keys: &[(&str, &'static str)]) -> Vec<(KeyChord, &'static str)> {
    keys.iter()
        .filter_map(|(chord, action)| KeyChord::parse(chord).ok().map(|c| (c, *action)))
        .collect()
}

/// The entry of [`EDITOR_ACTIONS`] equal to `name`, if any.
pub fn editor_action(name: &str) -> Option<&'static str> {
    EDITOR_ACTIONS.iter().copied().find(|a| *a == name)
}

/// [`EDITOR_DEFAULT_KEYS`] with the chords parsed.
pub fn editor_default_bindings() -> Vec<(KeyChord, &'static str)> {
    parsed(EDITOR_DEFAULT_KEYS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_name_known_actions_and_do_not_repeat_a_chord() {
        let parsed = editor_default_bindings();
        assert_eq!(parsed.len(), EDITOR_DEFAULT_KEYS.len());
        for (_, action) in &parsed {
            assert!(editor_action(action).is_some(), "{action}");
        }
        let viewer = viewer_default_bindings();
        assert_eq!(viewer.len(), VIEWER_DEFAULT_KEYS.len());
        for (_, action) in &viewer {
            assert!(viewer_action(action).is_some(), "{action}");
        }
        let mut chords: Vec<_> = parsed.iter().map(|(c, _)| c.to_string()).collect();
        let before = chords.len();
        chords.sort();
        chords.dedup();
        assert_eq!(chords.len(), before);
    }
}
