//! Find results shown as a temporary panel: real paths for operations,
//! "Find: <mask>" in the title and prompt, Enter reveals, Ctrl+PgUp leaves.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::dialog::{Dialog, FormKind};
use farm_tui::app::{App, Screen};
use farm_tui::event::AppEvent;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

fn find_and_panelize(app: &mut App, mask_suffix: &str) {
    fkey(app, 7, KeyModifiers::ALT);
    type_text(app, mask_suffix);
    key(app, KeyCode::Enter);
    let deadline = Instant::now() + WAIT;
    while matches!(app.screen(), Screen::Find(f) if f.running()) && Instant::now() < deadline {
        app.handle_event(AppEvent::Tick(Instant::now()));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(app.screen(), Screen::Find(f) if !f.running()));
    key(app, KeyCode::Char('p'));
    assert!(matches!(app.screen(), Screen::Panels));
}

fn tree_fixture() -> (tempfile::TempDir, tempfile::TempDir) {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    populate(
        left.path(),
        &[
            "a/",
            "a/b/",
            "a/b/deep.log",
            "top.log",
            "skip.txt",
            "a/mid.log",
        ],
    );
    (left, right)
}

#[test]
fn results_become_a_temporary_panel_with_relative_names() {
    let (left, right) = tree_fixture();
    let mut app = app(left.path(), right.path());
    find_and_panelize(&mut app, ".log");
    let panel = app.active_panel();
    assert!(panel.is_temporary());
    assert_eq!(panel.list_title(), Some("Find: *.log"));
    let sep = std::path::MAIN_SEPARATOR;
    let mut names: Vec<String> = panel.entries().skip(1).map(|e| e.name.clone()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            format!("a{sep}b{sep}deep.log"),
            format!("a{sep}mid.log"),
            "top.log".to_owned()
        ]
    );
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Find: *.log>"), "prompt\n{}", dump(&buf));
    assert!(contains(&buf, " Find: *.log "), "title\n{}", dump(&buf));
    assert!(contains(&buf, &format!("a{sep}b{sep}deep.log")));
}

#[test]
fn f5_copies_the_real_files_and_ctrl_pgup_leaves() {
    let (left, right) = tree_fixture();
    let mut app = app(left.path(), right.path());
    goto(&mut app, "skip.txt");
    find_and_panelize(&mut app, ".log");
    key(&mut app, KeyCode::Insert);
    for _ in 0..3 {
        key(&mut app, KeyCode::Insert);
    }
    assert_eq!(app.active_panel().selected_count(), 3);
    fkey(&mut app, 5, KeyModifiers::NONE);
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("copy dialog");
    };
    let FormKind::Transfer { sources, .. } = &form.kind else {
        panic!("transfer form");
    };
    let mut sources = sources.clone();
    sources.sort();
    let mut expected: Vec<PathBuf> = ["a/b/deep.log", "a/mid.log", "top.log"]
        .iter()
        .map(|p| left.path().join(p))
        .collect();
    expected.sort();
    assert_eq!(sources, expected);
    assert_eq!(
        form.text(0),
        format!("{}{}", right.path().display(), std::path::MAIN_SEPARATOR)
    );
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| a.tracker().active_count() == 0));
    for name in ["deep.log", "mid.log", "top.log"] {
        assert!(right.path().join(name).is_file(), "{name} copied");
    }
    assert!(
        app.active_panel().is_temporary(),
        "the job's refresh keeps the list"
    );

    press(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
    assert!(!app.active_panel().is_temporary());
    assert_eq!(app.active_panel().cwd(), left.path());
    assert_eq!(cursor_name(&app), "skip.txt", "back where we were");
    let buf = render(&mut app, W, H);
    assert!(!contains(&buf, "Find:"));
}

#[test]
fn deleting_from_the_panel_drops_the_row_and_enter_reveals() {
    let (left, right) = tree_fixture();
    let mut app = app(left.path(), right.path());
    find_and_panelize(&mut app, ".log");
    let sep = std::path::MAIN_SEPARATOR;
    goto(&mut app, "top.log");
    fkey(&mut app, 8, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| a.tracker().active_count() == 0));
    assert!(!left.path().join("top.log").exists());
    assert!(app.active_panel().is_temporary());
    assert!(!app.active_panel().entries().any(|e| e.name == "top.log"));

    goto(&mut app, &format!("a{sep}b{sep}deep.log"));
    key(&mut app, KeyCode::Enter);
    assert!(!app.active_panel().is_temporary());
    assert_eq!(app.active_panel().cwd(), left.path().join("a/b"));
    assert_eq!(cursor_name(&app), "deep.log");
}

#[test]
fn enter_on_the_parent_row_leaves_and_nothing_found_stays_put() {
    let (left, right) = tree_fixture();
    let mut app = app(left.path(), right.path());
    find_and_panelize(&mut app, ".log");
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert!(!app.active_panel().is_temporary());
    assert_eq!(app.active_panel().cwd(), left.path());

    find_and_panelize(&mut app, ".nomatch");
    assert!(!app.active_panel().is_temporary());
    assert!(app.message().is_some());
}
