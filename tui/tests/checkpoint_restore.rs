//! Restoring from the changes list: files added or modified since go to
//! the freedesktop trash under `$XDG_DATA_HOME`, then the checkpoint's
//! versions are copied back. Kept in its own test binary because it sets
//! that variable for the whole process.

#![cfg(all(unix, not(target_os = "macos")))]

#[path = "it/common/mod.rs"]
mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::tools::Tool;
use std::fs;
use std::time::Duration;

#[test]
fn f5_puts_the_checkpoint_back_and_trashes_what_is_newer() {
    let data = tempfile::tempdir().unwrap();
    // SAFETY: this test binary runs this single test, so no other thread
    // reads the environment concurrently.
    unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
    let proj = data.path().join("proj");
    fs::create_dir(&proj).unwrap();
    fs::write(proj.join("a.txt"), "a\n").unwrap();
    fs::write(proj.join("b.txt"), "b original\n").unwrap();
    fs::write(proj.join("keep.txt"), "k\n").unwrap();
    let store = data.path().join("store");
    fs::create_dir(&store).unwrap();
    let mut app = app(&proj, &proj).with_data_dir(store);

    fkey(&mut app, 10, KeyModifiers::CONTROL);
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| a
        .tool()
        .is_none()));
    fs::remove_file(proj.join("a.txt")).unwrap();
    fs::write(proj.join("b.txt"), "b agent edit\n").unwrap();
    fs::write(proj.join("c.txt"), "c new\n").unwrap();

    fkey(&mut app, 11, KeyModifiers::CONTROL);
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| matches!(
        a.tool(),
        Some(Tool::Changes(_))
    )));
    for _ in 0..3 {
        key(&mut app, KeyCode::Char(' '));
    }
    fkey(&mut app, 5, KeyModifiers::NONE);
    assert!(app.tool().is_none());

    assert!(pump_until(&mut app, Duration::from_secs(10), |a| {
        a.tracker().active_count() == 0 && !a.reading() && proj.join("a.txt").exists()
    }));
    assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "a\n");
    assert_eq!(
        fs::read_to_string(proj.join("b.txt")).unwrap(),
        "b original\n"
    );
    assert!(!proj.join("c.txt").exists());
    assert_eq!(fs::read_to_string(proj.join("keep.txt")).unwrap(), "k\n");
    let trash = data.path().join("Trash/files");
    assert_eq!(
        fs::read_to_string(trash.join("b.txt")).unwrap(),
        "b agent edit\n",
        "the agent's version is recoverable"
    );
    assert!(trash.join("c.txt").exists());
}
