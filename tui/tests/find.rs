//! Alt+F7 find: results stream in while the search runs, Enter jumps to
//! the file, Esc cancels.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Screen};
use farm_tui::event::AppEvent;
use std::time::{Duration, Instant};

fn find_results(app: &App) -> Vec<String> {
    match app.screen() {
        Screen::Find(f) => f
            .results()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect(),
        _ => Vec::new(),
    }
}

fn finished(app: &App) -> bool {
    matches!(app.screen(), Screen::Find(f) if !f.running())
}

/// Ticks the app until the search finishes.
fn wait_for_find(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !finished(app) && Instant::now() < deadline {
        app.handle_event(AppEvent::Tick(Instant::now()));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(finished(app), "find finished");
}

fn start_find(app: &mut App, mask_suffix: &str, content: &str) {
    fkey(app, 7, KeyModifiers::ALT);
    assert!(app.dialog().is_some(), "find dialog");
    type_text(app, mask_suffix);
    key(app, KeyCode::Tab);
    type_text(app, content);
    key(app, KeyCode::Enter);
    assert!(matches!(app.screen(), Screen::Find(_)));
}

#[test]
fn finds_by_mask_and_jumps_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    populate(
        dir.path(),
        &[
            "a/",
            "a/b/",
            "a/b/deep.log",
            "top.log",
            "skip.txt",
            "a/other.txt",
        ],
    );
    let mut app = app(dir.path(), dir.path());
    start_find(&mut app, ".log", "");
    wait_for_find(&mut app);
    let mut found = find_results(&app);
    found.sort();
    assert_eq!(found, ["deep.log", "top.log"]);

    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "found in"), "{}", dump(&buf));
    assert!(contains(&buf, "a/b/deep.log") || contains(&buf, "top.log"));

    let target = find_results(&app)
        .iter()
        .position(|n| n == "deep.log")
        .unwrap();
    for _ in 0..target {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.screen(), Screen::Panels));
    assert_eq!(app.active_panel().cwd(), dir.path().join("a/b"));
    assert_eq!(cursor_name(&app), "deep.log");
    assert_eq!(
        app.folder_history().last().map(|p| p.as_path()),
        Some(dir.path().join("a/b").as_path())
    );
}

#[test]
fn content_search_filters_matches() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["x/"]);
    std::fs::write(dir.path().join("one.txt"), "alpha\nNeedle\n").unwrap();
    std::fs::write(dir.path().join("x/two.txt"), "needle in x\n").unwrap();
    std::fs::write(dir.path().join("three.txt"), "nothing\n").unwrap();
    let mut app = app(dir.path(), dir.path());
    start_find(&mut app, "", "needle");
    wait_for_find(&mut app);
    let mut found = find_results(&app);
    found.sort();
    assert_eq!(found, ["one.txt", "two.txt"], "case-insensitive by default");
}

#[test]
fn escape_closes_and_bad_masks_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["f.txt"]);
    let mut app = app(dir.path(), dir.path());
    start_find(&mut app, "", "");
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
    assert_eq!(app.active_panel().cwd(), dir.path());

    fkey(&mut app, 7, KeyModifiers::ALT);
    type_text(&mut app, "[");
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.screen(), Screen::Panels));
    assert!(app.dialog().is_some(), "error box for an invalid mask");
}
