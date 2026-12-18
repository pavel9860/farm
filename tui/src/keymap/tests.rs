use super::*;
use farm_core::config::{ACTIONS, DEFAULT_KEYS, parse};

fn chord(text: &str) -> KeyChord {
    KeyChord::parse(text).unwrap()
}

fn bind(text: &str, action: &'static str) -> KeyBinding {
    KeyBinding {
        chord: chord(text),
        action,
    }
}

fn ev(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, mods)
}

#[test]
fn every_config_action_names_an_action_and_back() {
    for name in ACTIONS.iter().filter(|n| **n != "none") {
        let action = Action::from_name(name).unwrap_or_else(|| panic!("{name} has no action"));
        assert_eq!(action.name(), *name);
    }
    assert_eq!(NAMES.len(), ACTIONS.len() - 1);
    assert_eq!(Action::from_name("none"), None);
}

#[test]
fn defaults_cover_the_far_keymap() {
    let map = Keymap::default();
    assert_eq!(map.lookup(&chord("F5")), Some(Action::Copy));
    assert_eq!(map.lookup(&chord("shift+F8")), Some(Action::Delete));
    assert_eq!(map.lookup(&chord("shift+del")), Some(Action::Delete));
    assert_eq!(map.lookup(&chord("ctrl+r")), Some(Action::Refresh));
    assert_eq!(
        map.lookup(&chord("ctrl+shift+3")),
        Some(Action::SetBookmark(3))
    );
    assert_eq!(map.chords(Action::Delete).len(), 2);
    assert_eq!(map.lookup(&chord("alt+F1")), Some(Action::DriveLeft));
    assert_eq!(map.lookup(&chord("alt+F2")), Some(Action::DriveRight));
    assert_eq!(map.bindings.len(), DEFAULT_KEYS.len());
}

#[test]
fn a_user_chord_wins_and_the_action_keeps_its_other_keys() {
    let map = Keymap::new(KeymapPreset::Far, &[bind("ctrl+r", "quit")]);
    assert_eq!(map.lookup(&chord("ctrl+r")), Some(Action::Quit));
    assert_eq!(
        map.lookup(&chord("F10")),
        Some(Action::Quit),
        "old key stays"
    );
    assert!(
        map.chords(Action::Refresh).is_empty(),
        "refresh lost its only key"
    );
    let map = Keymap::new(KeymapPreset::Far, &[bind("ctrl+y", "refresh")]);
    assert_eq!(
        map.chords(Action::Refresh),
        vec![chord("ctrl+r"), chord("ctrl+y")]
    );
}

#[test]
fn none_unbinds_only_that_chord() {
    let map = Keymap::new(KeymapPreset::Far, &[bind("shift+F8", "none")]);
    assert_eq!(map.lookup(&chord("shift+F8")), None);
    assert_eq!(map.lookup(&chord("shift+del")), Some(Action::Delete));
}

#[test]
fn later_user_entries_win_for_the_same_chord() {
    let map = Keymap::new(
        KeymapPreset::Far,
        &[bind("ctrl+y", "view"), bind("ctrl+y", "edit")],
    );
    assert_eq!(map.lookup(&chord("ctrl+y")), Some(Action::Edit));
    assert!(!map.chords(Action::View).contains(&chord("ctrl+y")));
    let map = Keymap::new(
        KeymapPreset::Far,
        &[bind("ctrl+y", "view"), bind("ctrl+y", "none")],
    );
    assert_eq!(map.lookup(&chord("ctrl+y")), None);
}

#[test]
fn config_duplicates_reach_the_keymap_as_last_wins() {
    let parsed = parse(
        "[keys]\n\"alt+v\" = \"view\"\n\"Alt+V\" = \"edit\"\n",
        &["darcula"],
    );
    let map = Keymap::new(KeymapPreset::Far, &parsed.config.keys);
    assert_eq!(map.lookup(&chord("alt+v")), Some(Action::Edit));
}

#[test]
fn events_resolve_with_shift_and_case_normalised() {
    let map = Keymap::default();
    let ctrl_shift = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
    assert_eq!(
        map.resolve(&ev(KeyCode::Char('M'), ctrl_shift)),
        Some(Action::EditorRename)
    );
    assert_eq!(
        map.resolve(&ev(KeyCode::Char('m'), ctrl_shift)),
        Some(Action::EditorRename)
    );
    assert_eq!(
        map.resolve(&ev(KeyCode::Char('m'), KeyModifiers::CONTROL)),
        Some(Action::MultiRename)
    );
    assert_eq!(
        map.resolve(&ev(KeyCode::Char('R'), ctrl_shift)),
        Some(Action::Refresh),
        "unbound ctrl+shift+r falls back to ctrl+r"
    );
    assert_eq!(
        map.resolve(&ev(KeyCode::F(7), KeyModifiers::SHIFT)),
        None,
        "no shift fallback for function keys"
    );
    assert_eq!(
        map.resolve(&ev(KeyCode::Char('a'), KeyModifiers::NONE)),
        None
    );
    assert_eq!(
        chord_of(&ev(KeyCode::BackTab, KeyModifiers::SHIFT)),
        Some(chord("shift+tab"))
    );
}

#[test]
fn empty_line_layer_far_and_vim() {
    let mut far = Keymap::default();
    assert_eq!(
        far.empty_line('+', None),
        EmptyLine::Action(Action::SelectMask)
    );
    assert_eq!(far.empty_line('j', None), EmptyLine::Type);
    assert_eq!(far.empty_line('g', None), EmptyLine::Type);

    let mut vim = Keymap::new(KeymapPreset::Vim, &[]);
    assert_eq!(
        vim.empty_line('*', None),
        EmptyLine::Action(Action::InvertSelection)
    );
    assert_eq!(
        vim.empty_line('j', None),
        EmptyLine::Action(Action::CursorDown)
    );
    assert_eq!(
        vim.empty_line('G', None),
        EmptyLine::Action(Action::CursorEnd)
    );
    assert_eq!(vim.empty_line('x', None), EmptyLine::Type);
    assert_eq!(vim.empty_line('g', None), EmptyLine::Pending);
    let pending = vim.take_pending();
    assert_eq!(pending, Some('g'));
    assert_eq!(vim.take_pending(), None);
    assert_eq!(
        vim.empty_line('g', pending),
        EmptyLine::Action(Action::CursorHome)
    );
}

#[test]
fn pretty_names() {
    assert_eq!(pretty(&chord("ctrl+shift+m")), "Ctrl+Shift+M");
    assert_eq!(pretty(&chord("alt+F7")), "Alt+F7");
    assert_eq!(pretty(&chord("pgdn")), "PgDn");
    assert_eq!(pretty(&chord("ctrl+\\")), "Ctrl+\\");
    let map = Keymap::default();
    assert_eq!(map.label(Action::HistoryPrev), "Ctrl+E  Alt+Up");
    assert_eq!(map.label(Action::EditConfig), "");
}

#[test]
fn fkey_bar_follows_the_bindings() {
    let labels = Keymap::default().fkey_labels();
    assert_eq!(
        labels,
        [
            "Help", "Menu", "View", "Edit", "Copy", "RenMov", "MkFold", "Delete", "Option", "Quit",
            "", "Jobs"
        ]
    );
    let map = Keymap::new(
        KeymapPreset::Far,
        &[bind("F8", "none"), bind("F11", "tree")],
    );
    let labels = map.fkey_labels();
    assert_eq!(labels[7], "");
    assert_eq!(labels[10], "Tree");
}
