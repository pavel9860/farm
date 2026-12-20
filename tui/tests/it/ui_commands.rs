//! Every panels-screen command through its default key, and the keys this
//! release added: the delete dialog, settings and exit, Backspace, and
//! the editor's menu.

use crate::common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::config::{DEFAULT_KEYS, Key, KeyChord};
use farm_tui::app::dialog::{ConfirmKind, Dialog, MenuKind};
use farm_tui::app::{App, Screen};
use farm_tui::event::{AppEvent, Effect};
use std::fs;
use std::path::PathBuf;

const NONE: KeyModifiers = KeyModifiers::NONE;

fn tree() -> (tempfile::TempDir, App) {
    let dir = crate::tmp();
    populate(dir.path(), &["a.txt", "sub/", "sub/x.md"]);
    let app = app(dir.path(), dir.path());
    (dir, app)
}

fn confirm_buttons(app: &App) -> Option<Vec<String>> {
    match app.dialog() {
        Some(Dialog::Confirm(c)) => Some(c.buttons.clone()),
        _ => None,
    }
}

fn confirm_kind_is(app: &App, f: impl Fn(&ConfirmKind) -> bool) -> bool {
    matches!(app.dialog(), Some(Dialog::Confirm(c)) if f(&c.kind))
}

fn event_of(chord: &KeyChord) -> AppEvent {
    let code = match chord.key {
        Key::Char(c) => KeyCode::Char(c),
        Key::F(n) => KeyCode::F(n),
        Key::Enter => KeyCode::Enter,
        Key::Esc => KeyCode::Esc,
        Key::Tab => KeyCode::Tab,
        Key::Backspace => KeyCode::Backspace,
        Key::Delete => KeyCode::Delete,
        Key::Insert => KeyCode::Insert,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
    };
    let mut mods = KeyModifiers::NONE;
    for (held, m) in [
        (chord.ctrl, KeyModifiers::CONTROL),
        (chord.alt, KeyModifiers::ALT),
        (chord.shift, KeyModifiers::SHIFT),
    ] {
        if held {
            mods |= m;
        }
    }
    AppEvent::key(code, mods)
}

#[test]
fn every_default_chord_runs_renders_and_can_be_backed_out_of() {
    for (text, action) in DEFAULT_KEYS {
        let chord = KeyChord::parse(text).unwrap();
        let (_dir, mut app) = tree();
        goto(&mut app, "a.txt");
        app.handle_event(event_of(&chord));
        settle(&mut app);
        let buf = render(&mut app, W, H);
        assert!(
            buf.area.width > 0,
            "{text} ({action}) must leave a drawable screen"
        );
        // Whatever it opened (dialog, menu, tool, viewer, editor), Esc steps
        // out; a quit prompt and the editor's discard prompt need Esc too.
        for _ in 0..4 {
            key(&mut app, KeyCode::Esc);
            settle(&mut app);
        }
        assert!(
            matches!(app.screen(), Screen::Panels) && app.dialog().is_none(),
            "{text} ({action}): Esc did not return to the panels"
        );
    }
}

#[test]
fn f8_offers_trash_delete_permanently_and_cancel() {
    let (dir, mut app) = tree();
    goto(&mut app, "a.txt");
    fkey(&mut app, 8, NONE);
    assert_eq!(
        confirm_buttons(&app).unwrap(),
        ["Trash", "Delete permanently", "Cancel"]
    );
    assert!(confirm_kind_is(&app, |k| matches!(
        k,
        ConfirmKind::Trash(_)
    )));

    // Cancel leaves the file alone.
    key(&mut app, KeyCode::Esc);
    assert!(app.dialog().is_none() && dir.path().join("a.txt").exists());

    // "Delete permanently" asks once more, with Cancel focused.
    fkey(&mut app, 8, NONE);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    assert!(confirm_kind_is(&app, |k| matches!(
        k,
        ConfirmKind::Delete(_)
    )));
    assert_eq!(
        confirm_buttons(&app).unwrap(),
        ["Delete permanently", "Cancel"]
    );
    key(&mut app, KeyCode::Enter);
    assert!(
        app.dialog().is_none() && dir.path().join("a.txt").exists(),
        "default is Cancel"
    );

    // Confirmed, it deletes.
    press(&mut app, KeyCode::Delete, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    let gone = dir.path().join("a.txt");
    pump_until(&mut app, std::time::Duration::from_secs(10), |_| {
        !gone.exists()
    });
    assert!(!gone.exists());
}

#[test]
fn settings_and_exit_have_standard_keys() {
    let (_dir, mut app) = tree();
    for (code, mods) in [(KeyCode::F(9), NONE), (KeyCode::F(9), KeyModifiers::SHIFT)] {
        press(&mut app, code, mods);
        assert!(
            matches!(app.dialog(), Some(Dialog::Menu(m)) if m.kind == MenuKind::Options),
            "{code:?} {mods:?}"
        );
        key(&mut app, KeyCode::Esc);
    }
    for (code, mods) in [
        (KeyCode::F(10), NONE),
        (KeyCode::F(10), KeyModifiers::SHIFT),
    ] {
        press(&mut app, code, mods);
        assert!(
            confirm_kind_is(&app, |k| *k == ConfirmKind::Quit),
            "{code:?} {mods:?}"
        );
        key(&mut app, KeyCode::Esc);
    }
    // Confirming quit asks the runtime to leave.
    fkey(&mut app, 10, NONE);
    let fx = key(&mut app, KeyCode::Enter);
    assert!(fx.iter().any(|e| matches!(e, Effect::Quit { .. })));
}

fn cwd_name(app: &App) -> String {
    let p: PathBuf = app.active_panel().cwd().to_path_buf();
    p.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn backspace_goes_up_the_tree_unless_the_command_line_has_text() {
    let (dir, mut app) = tree();
    let top = cwd_name(&app);
    goto(&mut app, "sub");
    key(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert_eq!(cwd_name(&app), "sub");
    key(&mut app, KeyCode::Backspace);
    settle(&mut app);
    assert_eq!(cwd_name(&app), top, "Backspace is the parent folder");

    // With text on the command line it edits the text instead.
    goto(&mut app, "sub");
    key(&mut app, KeyCode::Enter);
    settle(&mut app);
    type_text(&mut app, "ab");
    key(&mut app, KeyCode::Backspace);
    assert_eq!(cwd_name(&app), "sub", "{:?}", dir.path());
    assert!(
        lines(&render(&mut app, W, H))
            .iter()
            .any(|l| l.contains("> a") || l.ends_with("a "))
    );
}

#[test]
fn the_editor_has_a_settings_menu_on_f9() {
    let dir = crate::tmp();
    fs::write(dir.path().join("a.txt"), "hi\n").unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "a.txt");
    fkey(&mut app, 4, NONE);
    assert!(matches!(app.screen(), Screen::Editor(_)));
    fkey(&mut app, 9, NONE);
    assert!(
        matches!(app.dialog(), Some(Dialog::Menu(m)) if m.kind == MenuKind::Options),
        "F9 opens the options menu over the editor"
    );
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Editor(_)), "still editing");
}
