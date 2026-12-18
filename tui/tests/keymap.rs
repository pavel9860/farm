//! The panels-screen keymap in the running app: `[keys]` bindings from a
//! config file, unbinding, reload through F9 > Edit config, the vim preset
//! and the F1 list generated from the keymap.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::dialog::{ConfirmKind, Dialog, FormKind, MenuKind};
use farm_tui::app::{App, Screen};
use farm_tui::event::{AppEvent, Effect};
use farm_tui::settings::LoadedConfig;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const NONE: KeyModifiers = KeyModifiers::NONE;

/// An app with `toml` written to a config file and loaded from it.
fn from_file(left: &Path, right: &Path, dir: &Path, toml: &str) -> App {
    let path = dir.join("config.toml");
    fs::write(&path, toml).unwrap();
    let loaded = LoadedConfig::from_file(path);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let mut app = app(left, right);
    app.apply_config(loaded);
    assert!(app.dialog().is_none());
    app
}

fn dirs() -> (TempDir, TempDir, TempDir) {
    let (l, r, c) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    populate(l.path(), &["a.txt", "b.txt", "c.txt", "d.txt", "sub/"]);
    (l, r, c)
}

fn is_form(app: &App, kind: FormKind) -> bool {
    matches!(app.dialog(), Some(Dialog::Form(f)) if f.kind == kind)
}

fn is_quit_prompt(app: &App) -> bool {
    matches!(app.dialog(), Some(Dialog::Confirm(c)) if c.kind == ConfirmKind::Quit)
}

fn close_dialog(app: &mut App) {
    key(app, KeyCode::Esc);
    assert!(app.dialog().is_none());
}

fn help_row(app: &App, what: &str) -> Option<String> {
    app.help_lines()
        .into_iter()
        .find(|(_, w)| w == what)
        .map(|(k, _)| k)
}

#[test]
fn a_binding_from_the_config_file_runs_its_action() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"ctrl+y\" = \"mkdir\"\n\"alt+F2\" = \"quit\"\n",
    );
    ctrl(&mut app, 'y');
    assert!(is_form(&app, FormKind::MakeDir), "ctrl+y opens make folder");
    close_dialog(&mut app);
    fkey(&mut app, 7, NONE);
    assert!(is_form(&app, FormKind::MakeDir), "F7 still works");
    close_dialog(&mut app);
    fkey(&mut app, 2, KeyModifiers::ALT);
    assert!(is_quit_prompt(&app));
}

#[test]
fn a_user_chord_replaces_the_default_action_of_that_chord() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"ctrl+r\" = \"quit\"\n",
    );
    ctrl(&mut app, 'r');
    assert!(is_quit_prompt(&app), "ctrl+r now quits");
    close_dialog(&mut app);
    fkey(&mut app, 10, NONE);
    assert!(is_quit_prompt(&app), "F10 keeps quitting");
}

#[test]
fn an_unbound_default_no_longer_fires_and_the_other_key_does() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"shift+F8\" = \"none\"\n\"F7\" = \"none\"\n",
    );
    goto(&mut app, "a.txt");
    fkey(&mut app, 8, KeyModifiers::SHIFT);
    assert!(app.dialog().is_none(), "shift+F8 is unbound");
    fkey(&mut app, 7, NONE);
    assert!(app.dialog().is_none(), "F7 is unbound");
    press(&mut app, KeyCode::Delete, KeyModifiers::SHIFT);
    assert!(
        matches!(app.dialog(), Some(Dialog::Confirm(c)) if matches!(c.kind, ConfirmKind::Delete(_))),
        "shift+del still deletes"
    );
}

#[test]
fn alt_letter_bindings_win_over_quick_search() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"alt+u\" = \"user_menu\"\n",
    );
    alt(&mut app, 'u');
    assert!(app.dialog().is_some(), "alt+u opens the user menu");
    assert_eq!(app.quick_search(), None);
    close_dialog(&mut app);
    alt(&mut app, 'c');
    assert_eq!(app.quick_search(), Some("c"), "other letters quick-search");
    assert_eq!(cursor_name(&app), "c.txt");
}

#[test]
fn enter_runs_a_typed_command_whatever_it_is_bound_to() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"enter\" = \"mkdir\"\n",
    );
    key(&mut app, KeyCode::Enter);
    assert!(is_form(&app, FormKind::MakeDir), "enter on an empty line");
    close_dialog(&mut app);
    type_text(&mut app, "echo hi");
    let fx = key(&mut app, KeyCode::Enter);
    assert!(
        matches!(fx.as_slice(), [Effect::RunShell { cmd, .. }] if cmd == "echo hi"),
        "{fx:?}"
    );
    assert!(app.dialog().is_none());
}

#[test]
fn reloading_the_config_rebuilds_the_keymap() {
    let (l, r, c) = dirs();
    let path = c.path().join("config.toml");
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"ctrl+y\" = \"mkdir\"\n",
    );
    fkey(&mut app, 9, NONE);
    key(&mut app, KeyCode::End);
    let fx = key(&mut app, KeyCode::Enter);
    assert!(matches!(fx.as_slice(), [Effect::Edit { .. }]), "{fx:?}");
    fs::write(&path, "[keys]\n\"ctrl+y\" = \"quit\"\n\"F10\" = \"none\"\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    assert_eq!(
        app.message().map(|m| m.text.as_str()),
        Some("Configuration reloaded")
    );
    fkey(&mut app, 10, NONE);
    assert!(app.dialog().is_none(), "F10 unbound by the reload");
    ctrl(&mut app, 'y');
    assert!(is_quit_prompt(&app), "ctrl+y rebound by the reload");
}

#[test]
fn vim_keys_move_the_cursor_on_an_empty_command_line() {
    let (l, r, c) = dirs();
    let mut app = from_file(l.path(), r.path(), c.path(), "[ui]\nkeymap = \"vim\"\n");
    key(&mut app, KeyCode::Home);
    let first = app.active_panel().cursor();
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.active_panel().cursor(), first + 2);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.active_panel().cursor(), first + 1);
    press(&mut app, KeyCode::Char('G'), KeyModifiers::SHIFT);
    assert_eq!(app.active_panel().cursor(), app.active_panel().len() - 1);
    key(&mut app, KeyCode::Char('g'));
    assert_eq!(
        app.active_panel().cursor(),
        app.active_panel().len() - 1,
        "a single g waits"
    );
    key(&mut app, KeyCode::Char('g'));
    assert_eq!(app.active_panel().cursor(), 0, "gg goes to the top");
    assert!(app.command_line().is_empty(), "nothing was typed");

    goto(&mut app, "sub");
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.active_panel().cwd(), l.path().join("sub"));
    key(&mut app, KeyCode::Char('h'));
    assert_eq!(app.active_panel().cwd(), l.path());
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "d");
    assert_eq!(app.quick_search(), Some("d"));
    assert_eq!(cursor_name(&app), "d.txt");
}

#[test]
fn vim_keys_type_once_the_command_line_has_text() {
    let (l, r, c) = dirs();
    let mut app = from_file(l.path(), r.path(), c.path(), "[ui]\nkeymap = \"vim\"\n");
    key(&mut app, KeyCode::Home);
    let at = app.active_panel().cursor();
    type_text(&mut app, "echo jkhlgG/");
    assert_eq!(app.command_line().text(), "echo jkhlgG/");
    assert_eq!(app.active_panel().cursor(), at, "the cursor did not move");
    key(&mut app, KeyCode::Esc);
    type_text(&mut app, "git log");
    assert_eq!(
        app.command_line().text(),
        "git log",
        "g then a letter types"
    );
    assert_eq!(app.active_panel().cursor(), at);
    key(&mut app, KeyCode::Esc);
    type_text(&mut app, " ls");
    assert_eq!(app.command_line().text(), " ls", "a leading space escapes");
    let fx = key(&mut app, KeyCode::Enter);
    assert!(
        matches!(fx.as_slice(), [Effect::RunShell { cmd, .. }] if cmd == "ls"),
        "{fx:?}"
    );
    assert_eq!(app.active_panel().cwd(), l.path());
}

#[test]
fn far_keymap_types_vim_letters() {
    let (l, r, c) = dirs();
    let mut app = from_file(l.path(), r.path(), c.path(), "");
    key(&mut app, KeyCode::Home);
    type_text(&mut app, "jk");
    assert_eq!(app.command_line().text(), "jk");
    assert_eq!(app.active_panel().cursor(), 0);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('*'));
    assert!(app.active_panel().selected_count() > 0, "gray * inverts");
}

#[test]
fn help_reflects_rebinding_and_unbinding() {
    let (l, r, c) = dirs();
    let default = app(l.path(), r.path());
    assert_eq!(
        help_row(&default, "Re-read both panels").as_deref(),
        Some("Ctrl+R")
    );
    assert_eq!(
        help_row(
            &default,
            "Sort by name / extension / time / size / unsorted"
        )
        .as_deref(),
        Some("Ctrl+F3..F7")
    );
    assert_eq!(
        help_row(&default, "Multi-rename (also F9 → Commands)").as_deref(),
        Some("Ctrl+M*")
    );
    assert_eq!(help_row(&default, "Edit the config file"), None);

    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"ctrl+y\" = \"refresh\"\n\"F3\" = \"none\"\n\"alt+e\" = \"edit_config\"\n\"alt+m\" = \"multi_rename\"\n",
    );
    assert_eq!(
        help_row(&app, "Re-read both panels").as_deref(),
        Some("Ctrl+R Ctrl+Y")
    );
    assert_eq!(
        help_row(&app, "View; on folders: compute their sizes (Esc stops)"),
        None,
        "view has no key left"
    );
    assert_eq!(
        help_row(&app, "Edit the config file").as_deref(),
        Some("Alt+E")
    );
    assert_eq!(
        help_row(&app, "Multi-rename (also F9 → Commands)").as_deref(),
        Some("Ctrl+M* Alt+M")
    );
    fkey(&mut app, 1, NONE);
    assert!(matches!(app.screen(), Screen::Help { .. }));
    let buf = render(&mut app, W, 200);
    assert!(contains(&buf, "Ctrl+R Ctrl+Y"), "{}", dump(&buf));
    assert!(contains(&buf, "Alt+E"));
}

#[test]
fn help_lists_the_vim_keys_only_with_the_vim_preset() {
    let (l, r, c) = dirs();
    let far = app(l.path(), r.path());
    assert!(!far.help_lines().iter().any(|(k, _)| k == "gg"));
    let vim = from_file(l.path(), r.path(), c.path(), "[ui]\nkeymap = \"vim\"\n");
    let lines = vim.help_lines();
    assert!(lines.iter().any(|(k, w)| k == "gg" && w == "First entry"));
    assert!(lines.iter().any(|(k, w)| k == "j" && w == "Cursor down"));
}

#[test]
fn the_commands_menu_shows_the_bound_keys() {
    let (l, r, c) = dirs();
    let mut app = from_file(
        l.path(),
        r.path(),
        c.path(),
        "[keys]\n\"alt+a\" = \"attributes\"\n\"ctrl+a\" = \"none\"\n",
    );
    fkey(&mut app, 9, NONE);
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Enter);
    let Some(Dialog::Menu(menu)) = app.dialog() else {
        panic!("commands menu");
    };
    assert_eq!(menu.kind, MenuKind::Tools);
    let attrs = menu.items.iter().find(|(l, _)| l == "Attributes…").unwrap();
    assert_eq!(attrs.1, "Alt+A");
}

#[test]
fn config_warnings_for_legacy_terminal_chords_are_shown() {
    let (l, r, c) = dirs();
    let path = c.path().join("config.toml");
    fs::write(&path, "[keys]\n\"ctrl+i\" = \"view\"\n").unwrap();
    let loaded = LoadedConfig::from_file(path);
    assert_eq!(loaded.diagnostics.len(), 1);
    assert!(!loaded.has_errors());
    let mut app = app(l.path(), r.path());
    app.apply_config(loaded);
    let Some(Dialog::Message(m)) = app.dialog() else {
        panic!("warnings are shown");
    };
    assert!(
        m.lines.iter().any(|l| l.contains("arrives as tab")),
        "{:?}",
        m.lines
    );
    close_dialog(&mut app);
    goto(&mut app, "a.txt");
    press(&mut app, KeyCode::Char('i'), KeyModifiers::CONTROL);
    assert!(matches!(app.screen(), Screen::Viewer(_)), "still bound");
}

#[test]
fn check_config_warns_about_key_problems_but_passes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(
        &path,
        "[ui]\nkeymap = \"vim\"\n[keys]\n\"ctrl+m\" = \"view\"\n\"ctrl+y\" = \"edit\"\n\"Ctrl+Y\" = \"quit\"\n\"ctrl+k\" = \"none\"\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_farm"))
        .arg("--check-config")
        .env("FARM_CONFIG", &path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "warnings alone pass");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("line 4, column 1: warning: ctrl+m arrives as enter"),
        "{err}"
    );
    assert!(
        err.contains("line 6, column 1: warning:") && err.contains("later entry wins"),
        "{err}"
    );
    assert!(err.contains("ctrl+k has no default binding"), "{err}");
    fs::write(&path, "[keys]\n\"ctrl+y\" = \"nonsense\"\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_farm"))
        .arg("--check-config")
        .env("FARM_CONFIG", &path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}
