//! F3 on folders computes recursive sizes in the background; the Size
//! column, the info line and the selection total show them.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Screen};
use farm_tui::event::AppEvent;
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

const NONE: KeyModifiers = KeyModifiers::NONE;

fn tree(root: &Path) {
    populate(root, &["alpha/", "alpha/inner/", "beta/", "file.txt"]);
    fs::write(root.join("alpha/one"), vec![b'x'; 3000]).unwrap();
    fs::write(root.join("alpha/inner/two"), vec![b'x'; 2000]).unwrap();
    fs::write(root.join("beta/three"), vec![b'x'; 1000]).unwrap();
}

fn message(app: &App) -> String {
    app.message().map(|m| m.text.clone()).unwrap_or_default()
}

/// Ticks until no folder size is being computed.
fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.sizes_computing() {
        assert!(Instant::now() < deadline, "sizes never arrived");
        std::thread::sleep(Duration::from_millis(2));
        app.handle_event(AppEvent::Tick(Instant::now()));
    }
}

/// Position of the first cell where `needle` starts.
fn find_cell(buf: &Buffer, needle: &str) -> (u16, u16) {
    for (y, line) in lines(buf).iter().enumerate() {
        if let Some(at) = line.find(needle) {
            let x = unicode_width::UnicodeWidthStr::width(&line[..at]);
            return (x as u16, y as u16);
        }
    }
    panic!("{needle:?} not on screen:\n{}", dump(buf));
}

fn row<'a>(rows: &'a [String], name: &str) -> &'a str {
    rows.iter()
        .find(|l| l.contains(&format!("│{name} ")) || l.contains(&format!("║{name} ")))
        .unwrap_or_else(|| panic!("no row for {name}:\n{}", rows.join("\n")))
}

#[test]
fn f3_on_a_folder_shows_its_size_instead_of_dir() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut app = app(dir.path(), dir.path());
    fkey(&mut app, 2, KeyModifiers::CONTROL);
    goto(&mut app, "alpha");
    fkey(&mut app, 3, NONE);
    assert!(
        matches!(app.screen(), Screen::Panels),
        "no viewer for a folder"
    );
    assert!(app.sizes_computing());
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "computing…"), "{}", dump(&buf));

    settle(&mut app);
    let buf = render(&mut app, W, H);
    let rows = lines(&buf);
    assert!(row(&rows, "alpha").contains("4.9K"), "{}", dump(&buf));
    let (x, y) = find_cell(&buf, "4.9K");
    let italic = buf[(x, y)].modifier.contains(Modifier::ITALIC);
    assert!(italic, "computed sizes are styled apart from file sizes");
    assert!(row(&rows, "beta").contains("<DIR>"), "{}", dump(&buf));
    assert!(!contains(&buf, "computing…"));
    assert_eq!(message(&app), "alpha: 4.9K in 2 files, 1 folders");
}

#[test]
fn selected_folders_are_all_computed_and_counted_in_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut app = app(dir.path(), dir.path());
    for name in ["alpha", "beta", "file.txt"] {
        goto(&mut app, name);
        key(&mut app, KeyCode::Insert);
    }
    goto(&mut app, "beta");
    fkey(&mut app, 3, NONE);
    settle(&mut app);

    assert_eq!(message(&app), "2 folders: 5.9K in 3 files, 1 folders");
    // 3000 + 2000 + 1000 in folders plus the 8-byte file.
    assert_eq!(app.selected_bytes(0), 6008);
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "3 selected, 5.9K"), "{}", dump(&buf));
}

#[test]
fn esc_stops_the_calculation() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut app = app(dir.path(), dir.path());
    type_text(&mut app, "ls");
    goto(&mut app, "alpha");
    fkey(&mut app, 3, NONE);
    key(&mut app, KeyCode::Esc);

    assert!(!app.sizes_computing());
    assert_eq!(message(&app), "Folder size calculation stopped");
    assert_eq!(app.command_line().text(), "ls", "the first Esc only stops");
    std::thread::sleep(Duration::from_millis(100));
    app.handle_event(AppEvent::Tick(Instant::now()));
    let alpha = app.active_panel().cursor_entry().unwrap().clone();
    assert_eq!(app.dir_size(&alpha), None, "late results are dropped");
}

#[test]
fn a_change_inside_the_folder_drops_its_size() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "alpha");
    fkey(&mut app, 3, NONE);
    settle(&mut app);
    let alpha = app.active_panel().cursor_entry().unwrap().clone();
    assert!(app.dir_size(&alpha).is_some());

    app.handle_event(AppEvent::DirsChanged(vec![dir.path().join("alpha/inner")]));

    assert_eq!(app.dir_size(&alpha), None);
}
