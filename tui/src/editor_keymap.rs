//! The keymaps of the built-in editor and viewer: built-in chords with
//! `[editor_keys]` and `[viewer_keys]` laid over them.

use crate::keymap::chord_of;
use crossterm::event::KeyEvent;
use farm_core::config::{
    Key, KeyBinding, KeyChord, editor_default_bindings, viewer_default_bindings,
};

/// A command of the built-in editor; one per name in
/// [`farm_core::config::EDITOR_ACTIONS`] except `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum EditorAction {
    Save,
    Quit,
    Undo,
    Redo,
    DeleteLine,
    SelectAll,
    Copy,
    Cut,
    Paste,
    ToggleSyntax,
    NextEncoding,
    PreviousEncoding,
    TrimWhitespace,
    Find,
    FindNext,
    Options,
}

const NAMES: &[(&str, EditorAction)] = &[
    ("save", EditorAction::Save),
    ("quit", EditorAction::Quit),
    ("undo", EditorAction::Undo),
    ("redo", EditorAction::Redo),
    ("delete_line", EditorAction::DeleteLine),
    ("select_all", EditorAction::SelectAll),
    ("copy", EditorAction::Copy),
    ("cut", EditorAction::Cut),
    ("paste", EditorAction::Paste),
    ("toggle_syntax", EditorAction::ToggleSyntax),
    ("next_encoding", EditorAction::NextEncoding),
    ("previous_encoding", EditorAction::PreviousEncoding),
    ("trim_whitespace", EditorAction::TrimWhitespace),
    ("find", EditorAction::Find),
    ("find_next", EditorAction::FindNext),
    ("options", EditorAction::Options),
];

impl EditorAction {
    /// The action called `name` in the config (`none` is no action).
    pub fn from_name(name: &str) -> Option<EditorAction> {
        NAMES.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    /// The action's config name.
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(_, a)| *a == self)
            .map_or("none", |(n, _)| n)
    }
}

/// Chord bindings of one screen: built-in chords with a user's laid over.
#[derive(Debug, Clone)]
struct Bindings<A> {
    list: Vec<(KeyChord, A)>,
}

impl<A: Copy> Bindings<A> {
    /// `defaults` with `user` laid over: a user chord replaces whatever the
    /// chord did; `none` (no action named) unbinds it.
    fn new(
        defaults: Vec<(KeyChord, &'static str)>,
        user: &[KeyBinding],
        from_name: fn(&str) -> Option<A>,
    ) -> Bindings<A> {
        let mut list: Vec<(KeyChord, A)> = defaults
            .into_iter()
            .filter_map(|(c, name)| from_name(name).map(|a| (c, a)))
            .collect();
        for b in user {
            list.retain(|(c, _)| *c != b.chord);
            if let Some(action) = from_name(b.action) {
                list.push((b.chord, action));
            }
        }
        Bindings { list }
    }

    fn lookup(&self, chord: &KeyChord) -> Option<A> {
        self.list.iter().find(|(c, _)| c == chord).map(|(_, a)| *a)
    }

    /// The action for a key event. A Ctrl+letter chord with Shift and no
    /// binding of its own falls back to the chord without Shift.
    fn resolve(&self, key: &KeyEvent) -> Option<A> {
        let chord = chord_of(key)?;
        self.lookup(&chord).or_else(|| {
            (chord.shift && chord.ctrl && matches!(chord.key, Key::Char(_))).then_some(())?;
            self.lookup(&KeyChord {
                shift: false,
                ..chord
            })
        })
    }
}

/// The editor keymap in effect.
#[derive(Debug, Clone)]
pub struct EditorKeymap(Bindings<EditorAction>);

impl Default for EditorKeymap {
    fn default() -> Self {
        EditorKeymap::new(&[])
    }
}

impl EditorKeymap {
    /// The built-in keymap with `[editor_keys]` bindings laid over it.
    pub fn new(user: &[KeyBinding]) -> EditorKeymap {
        EditorKeymap(Bindings::new(
            editor_default_bindings(),
            user,
            EditorAction::from_name,
        ))
    }

    /// The action bound to exactly `chord`.
    pub fn lookup(&self, chord: &KeyChord) -> Option<EditorAction> {
        self.0.lookup(chord)
    }

    /// The action for a key event.
    pub fn resolve(&self, key: &KeyEvent) -> Option<EditorAction> {
        self.0.resolve(key)
    }
}

/// A command of the built-in viewer; one per name in
/// [`farm_core::config::VIEWER_ACTIONS`] except `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ViewerAction {
    Quit,
    ToggleWrap,
    ToggleHex,
    ToggleSyntax,
    Follow,
    Find,
    FindNext,
    FindPrevious,
}

const VIEWER_NAMES: &[(&str, ViewerAction)] = &[
    ("quit", ViewerAction::Quit),
    ("toggle_wrap", ViewerAction::ToggleWrap),
    ("toggle_hex", ViewerAction::ToggleHex),
    ("toggle_syntax", ViewerAction::ToggleSyntax),
    ("follow", ViewerAction::Follow),
    ("find", ViewerAction::Find),
    ("find_next", ViewerAction::FindNext),
    ("find_previous", ViewerAction::FindPrevious),
];

impl ViewerAction {
    /// The action called `name` in the config (`none` is no action).
    pub fn from_name(name: &str) -> Option<ViewerAction> {
        VIEWER_NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, a)| *a)
    }

    /// The action's config name.
    pub fn name(self) -> &'static str {
        VIEWER_NAMES
            .iter()
            .find(|(_, a)| *a == self)
            .map_or("none", |(n, _)| n)
    }
}

/// The viewer keymap in effect.
#[derive(Debug, Clone)]
pub struct ViewerKeymap(Bindings<ViewerAction>);

impl Default for ViewerKeymap {
    fn default() -> Self {
        ViewerKeymap::new(&[])
    }
}

impl ViewerKeymap {
    /// The built-in keymap with `[viewer_keys]` bindings laid over it.
    pub fn new(user: &[KeyBinding]) -> ViewerKeymap {
        ViewerKeymap(Bindings::new(
            viewer_default_bindings(),
            user,
            ViewerAction::from_name,
        ))
    }

    /// The action for a key event.
    pub fn resolve(&self, key: &KeyEvent) -> Option<ViewerAction> {
        self.0.resolve(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};
    use farm_core::config::{EDITOR_ACTIONS, parse};

    fn ev(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    #[test]
    fn every_config_action_names_an_action_and_back() {
        for name in EDITOR_ACTIONS.iter().filter(|n| **n != "none") {
            let action = EditorAction::from_name(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(action.name(), *name);
        }
        assert_eq!(EditorAction::from_name("none"), None);
    }

    #[test]
    fn viewer_actions_round_trip_and_rebind() {
        for name in farm_core::config::VIEWER_ACTIONS
            .iter()
            .filter(|n| **n != "none")
        {
            let a = ViewerAction::from_name(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(a.name(), *name);
        }
        let parsed = parse(
            "[viewer_keys]\n\"F3\" = \"none\"\n\"ctrl+w\" = \"toggle_wrap\"\n",
            &[],
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let map = ViewerKeymap::new(&parsed.config.viewer_keys);
        let k = |c, m| ev(c, m);
        assert_eq!(map.resolve(&k(KeyCode::F(3), KeyModifiers::NONE)), None);
        assert_eq!(
            map.resolve(&k(KeyCode::Esc, KeyModifiers::NONE)),
            Some(ViewerAction::Quit)
        );
        assert_eq!(
            map.resolve(&k(KeyCode::Char('w'), KeyModifiers::CONTROL)),
            Some(ViewerAction::ToggleWrap)
        );
    }

    #[test]
    fn defaults_resolve_and_a_user_chord_replaces_one() {
        let map = EditorKeymap::default();
        let ctrl = |c| ev(KeyCode::Char(c), KeyModifiers::CONTROL);
        assert_eq!(map.resolve(&ctrl('s')), Some(EditorAction::Save));
        assert_eq!(
            map.resolve(&ev(
                KeyCode::Char('S'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            )),
            Some(EditorAction::Save)
        );
        assert_eq!(map.resolve(&ctrl('q')), None);

        let parsed = parse(
            "[editor_keys]\n\"ctrl+s\" = \"none\"\n\"ctrl+q\" = \"save\"\n",
            &[],
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let map = EditorKeymap::new(&parsed.config.editor_keys);
        assert_eq!(map.resolve(&ctrl('s')), None);
        assert_eq!(map.resolve(&ctrl('q')), Some(EditorAction::Save));
        assert_eq!(
            map.resolve(&ev(KeyCode::F(2), KeyModifiers::NONE)),
            Some(EditorAction::Save),
            "the action's other keys keep working"
        );
    }
}
