//! F8 end to end: the confirmed trash job moves the file into the
//! freedesktop trash under `$XDG_DATA_HOME`. Kept in its own test binary
//! because it sets that variable for the whole process.

#![cfg(all(unix, not(target_os = "macos")))]

#[path = "it/common/mod.rs"]
mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::dialog::Dialog;
use std::time::Duration;

#[test]
fn f8_moves_the_cursor_file_to_the_trash() {
    let data = tempfile::tempdir().unwrap();
    // SAFETY: this test binary runs this single test, so no other thread
    // reads the environment concurrently.
    unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
    let dir = tempfile::tempdir_in(data.path()).unwrap();
    populate(dir.path(), &["doomed.txt", "kept.txt"]);
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "doomed.txt");
    fkey(&mut app, 8, KeyModifiers::NONE);
    assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| a
        .tracker()
        .active_count()
        == 0
        && !a.reading()));
    assert!(!dir.path().join("doomed.txt").exists());
    assert!(dir.path().join("kept.txt").exists());
    assert!(data.path().join("Trash/files/doomed.txt").exists());
    assert!(data.path().join("Trash/info/doomed.txt.trashinfo").exists());
    assert!(app.active_panel().entries().all(|e| e.name != "doomed.txt"));
}
