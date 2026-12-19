//! `[keys]` and `ui.keymap`: duplicate chords, unbinding, chords legacy
//! terminals cannot send, and the keymap preset.

use farm_core::config::{KeyChord, KeymapPreset, Severity, default_bindings, parse};

const THEMES: &[&str] = &["darcula"];

fn warnings(text: &str) -> Vec<String> {
    parse(text, THEMES)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.to_string())
        .collect()
}

#[test]
fn a_chord_given_twice_warns_and_the_later_entry_wins() {
    let text = "[keys]\n\"ctrl+y\" = \"refresh\"\n\"Ctrl+Y\" = \"quit\"\n";
    let parsed = parse(text, THEMES);
    assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
    let keys = &parsed.config.keys;
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].action, "quit");
    assert_eq!(keys[0].chord, KeyChord::parse("ctrl+y").unwrap());
    let w = warnings(text);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("line 3, column 1: warning:"), "{}", w[0]);
    assert!(w[0].contains("later entry wins"), "{}", w[0]);
}

#[test]
fn unbinding_a_default_is_silent_and_unbinding_nothing_warns() {
    assert!(warnings("[keys]\n\"ctrl+h\" = \"none\"\n").is_empty());
    let w = warnings("[keys]\n\"ctrl+y\" = \"none\"\n");
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("no default binding"), "{}", w[0]);
}

#[test]
fn chords_legacy_terminals_cannot_send_warn() {
    let text = "[keys]\n\"ctrl+m\" = \"view\"\n\"ctrl+i\" = \"edit\"\n\"ctrl+[\" = \"quit\"\n\"ctrl+y\" = \"help\"\n";
    let parsed = parse(text, THEMES);
    assert!(!parsed.has_errors());
    assert_eq!(parsed.config.keys.len(), 4, "warned chords still bind");
    let w = warnings(text);
    assert_eq!(w.len(), 3, "{w:?}");
    assert!(w[0].contains("arrives as enter") && w[0].starts_with("line 2"));
    assert!(w[1].contains("arrives as tab"));
    assert!(w[2].contains("arrives as esc"));
    assert!(
        warnings("[keys]\n\"ctrl+m\" = \"none\"\n").is_empty(),
        "unbinding such a chord is fine"
    );
}

#[test]
fn keymap_preset_parses_and_rejects_unknown_names() {
    assert_eq!(parse("", THEMES).config.ui.keymap, KeymapPreset::Far);
    let vim = parse("[ui]\nkeymap = \"VIM\"\n", THEMES);
    assert!(vim.diagnostics.is_empty());
    assert_eq!(vim.config.ui.keymap, KeymapPreset::Vim);
    let bad = parse("[ui]\nkeymap = \"emacs\"\n", THEMES);
    assert!(bad.has_errors());
    assert!(bad.diagnostics[0].message.contains("use far or vim"));
    assert_eq!(bad.config.ui.keymap, KeymapPreset::Far);
}

#[test]
fn every_default_chord_is_writable_in_the_config() {
    for (chord, _) in default_bindings() {
        assert_eq!(KeyChord::parse(&chord.to_string()), Ok(chord), "{chord}");
    }
}
