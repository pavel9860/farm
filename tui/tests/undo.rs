//! Ctrl+Z undoes the newest move, rename or new folder, and the jobs
//! screen lists what can be undone.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::App;
use std::fs;
use std::time::Duration;

const NONE: KeyModifiers = KeyModifiers::NONE;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const WAIT: Duration = Duration::from_secs(10);

fn idle(app: &App) -> bool {
    app.tracker().active_count() == 0
}

fn message(app: &App) -> String {
    app.message().map(|m| m.text.clone()).unwrap_or_default()
}

/// Presses Ctrl+Z and waits for the undo job to finish.
fn undo(app: &mut App) {
    ctrl(app, 'z');
    assert!(pump_until(app, WAIT, idle));
}

fn rename_cursor(app: &mut App, new_name: &str) {
    fkey(app, 6, SHIFT);
    key(app, KeyCode::End);
    for _ in 0..100 {
        key(app, KeyCode::Backspace);
    }
    type_text(app, new_name);
    key(app, KeyCode::Enter);
}

#[test]
fn ctrl_z_with_nothing_recorded_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path(), dir.path());
    ctrl(&mut app, 'z');
    assert_eq!(message(&app), "Nothing to undo");
}

#[test]
fn new_nested_folder_is_undone() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path(), dir.path());
    fkey(&mut app, 7, NONE);
    type_text(&mut app, "a/b");
    key(&mut app, KeyCode::Enter);
    assert!(dir.path().join("a/b").is_dir());

    undo(&mut app);

    assert!(!dir.path().join("a").exists());
    assert_eq!(message(&app), "Undone: Make folder a/b");
    assert!(app.panel(0).entries().all(|e| e.name != "a"));
}

#[test]
fn move_to_the_other_panel_is_undone() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    populate(left.path(), &["doc.txt", "sub/", "sub/inner"]);
    let mut app = app(left.path(), right.path());
    goto(&mut app, "sub");
    fkey(&mut app, 6, NONE);
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, idle));
    assert!(right.path().join("sub/inner").exists());

    undo(&mut app);

    assert_eq!(
        fs::read(left.path().join("sub/inner")).unwrap(),
        b"sub/inner"
    );
    assert!(!right.path().join("sub").exists());
    assert!(app.undo_journal().is_empty());
}

#[test]
fn rename_is_undone_and_an_occupied_name_keeps_it_undoable() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["old.txt"]);
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "old.txt");
    rename_cursor(&mut app, "new.txt");
    assert!(dir.path().join("new.txt").exists());

    fs::write(dir.path().join("old.txt"), "someone else").unwrap();
    undo(&mut app);
    let refused = message(&app);
    assert!(
        refused.starts_with("Cannot undo Rename old.txt"),
        "{refused}"
    );
    assert!(refused.contains("already exists"), "{refused}");
    assert_eq!(app.undo_journal().len(), 1, "still undoable");
    assert_eq!(
        fs::read_to_string(dir.path().join("old.txt")).unwrap(),
        "someone else"
    );

    fs::remove_file(dir.path().join("old.txt")).unwrap();
    undo(&mut app);
    assert_eq!(fs::read(dir.path().join("old.txt")).unwrap(), b"old.txt");
    assert!(!dir.path().join("new.txt").exists());
    assert_eq!(message(&app), "Undone: Rename old.txt → new.txt");
}

#[test]
fn jobs_screen_lists_the_undo_history_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path(), dir.path());
    for name in ["first", "second"] {
        fkey(&mut app, 7, NONE);
        type_text(&mut app, name);
        key(&mut app, KeyCode::Enter);
    }
    fkey(&mut app, 12, NONE);
    let buf = render(&mut app, W, H);
    let rows = lines(&buf);
    let at = |needle: &str| {
        rows.iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle:?} in\n{}", dump(&buf)))
    };
    assert!(at("Undo history") < at("Make folder second"));
    assert!(at("Make folder second") < at("Make folder first"));
}
