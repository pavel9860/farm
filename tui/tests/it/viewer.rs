//! The F3 viewer screen: opening, scrolling, modes, search, follow and
//! resizing, checked through the rendered screen.

use crate::common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Screen};
use farm_tui::event::AppEvent;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

/// Opens `name` in `dir` with F3.
fn view(dir: &Path, name: &str) -> App {
    let mut app = app(dir, dir);
    goto(&mut app, name);
    fkey(&mut app, 3, KeyModifiers::NONE);
    assert!(matches!(app.screen(), Screen::Viewer(_)), "viewer opened");
    app
}

fn numbered(lines: usize) -> String {
    (1..=lines).map(|i| format!("line {i:03}\n")).collect()
}

fn searching(app: &App) -> bool {
    matches!(app.screen(), Screen::Viewer(v) if v.is_searching())
}

/// Ticks until the background search has finished.
fn finish_search(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while searching(app) {
        assert!(Instant::now() < deadline, "search did not finish");
        std::thread::sleep(Duration::from_millis(2));
        app.handle_event(AppEvent::Tick(Instant::now()));
    }
}

/// Starts a search from the F7 dialog without waiting for it.
fn start_search(app: &mut App, text: &str) {
    fkey(app, 7, KeyModifiers::NONE);
    assert!(app.dialog().is_some(), "search dialog");
    // The field starts with the previous query.
    ctrl(app, 'w');
    type_text(app, text);
    key(app, KeyCode::Enter);
    assert!(app.dialog().is_none());
}

fn search(app: &mut App, text: &str) {
    start_search(app, text);
    finish_search(app);
}

/// Shift+F7 or Alt+F7, waiting for the result.
fn repeat_search(app: &mut App, mods: KeyModifiers) {
    press(app, KeyCode::F(7), mods);
    finish_search(app);
}

#[test]
fn status_line_text_and_keybar() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.txt"), numbered(100)).unwrap();
    let mut app = view(dir.path(), "notes.txt");
    let buf = render(&mut app, W, H);
    let rows = lines(&buf);
    assert!(rows[0].starts_with(" notes.txt"), "{}", rows[0]);
    assert!(rows[0].contains("UTF-8  text"), "{}", rows[0]);
    assert!(rows[1].starts_with("line 001"));
    assert!(rows[28].starts_with("line 028"));
    assert!(rows[29].contains("Wrap") && rows[29].contains("Search"));
}

#[test]
fn scrolling_keys_move_through_the_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.txt"), numbered(100)).unwrap();
    let mut app = view(dir.path(), "notes.txt");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert!(lines(&render(&mut app, W, H))[1].starts_with("line 003"));
    key(&mut app, KeyCode::PageDown);
    assert!(lines(&render(&mut app, W, H))[1].starts_with("line 031"));
    key(&mut app, KeyCode::End);
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[28].starts_with("line 100"), "{}", dump(&buf));
    assert!(lines(&buf)[0].contains("100%"));
    key(&mut app, KeyCode::Home);
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[1].starts_with("line 001"));
    assert!(lines(&buf)[0].contains("  0%"));
    key(&mut app, KeyCode::Right);
    assert!(lines(&render(&mut app, W, H))[1].starts_with("ine 001"));
}

#[test]
fn hex_and_wrap_modes_toggle() {
    let dir = tempfile::tempdir().unwrap();
    let long = format!("{}END\n", "x".repeat(150));
    fs::write(dir.path().join("long.txt"), &long).unwrap();
    let mut app = view(dir.path(), "long.txt");
    assert!(!contains(&render(&mut app, W, H), "END"));

    fkey(&mut app, 2, KeyModifiers::NONE);
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[0].contains("text, wrap"));
    assert!(lines(&buf)[2].starts_with(&format!("{}END", "x".repeat(50))));
    assert!(lines(&buf)[29].contains("Unwrap"));

    fkey(&mut app, 4, KeyModifiers::NONE);
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[0].contains("hex"));
    assert!(contains(&buf, "78 78 78 78"), "{}", dump(&buf));
    assert!(lines(&buf)[29].contains("Text"));
    fkey(&mut app, 4, KeyModifiers::NONE);
    assert!(lines(&render(&mut app, W, H))[0].contains("text, wrap"));
}

#[test]
fn search_highlights_and_repeats_with_wraparound() {
    let dir = tempfile::tempdir().unwrap();
    let mut text = numbered(60);
    text.push_str("needle here\n");
    text.push_str(&numbered(10));
    fs::write(dir.path().join("hay.txt"), text).unwrap();
    let mut app = view(dir.path(), "hay.txt");

    search(&mut app, "needle");
    let buf = render(&mut app, W, H);
    let y = lines(&buf)
        .iter()
        .position(|l| l.starts_with("needle here"))
        .expect("match scrolled into view");
    let highlight = app.styles().highlight();
    assert_eq!(buf[(0, y as u16)].bg, highlight.bg.unwrap());
    assert_ne!(buf[(7, y as u16)].bg, highlight.bg.unwrap());

    repeat_search(&mut app, KeyModifiers::SHIFT);
    let buf = render(&mut app, W, H);
    assert!(
        lines(&buf)[0].contains("Search wrapped around"),
        "{}",
        lines(&buf)[0]
    );
    assert!(contains(&buf, "needle here"));

    search(&mut app, "absent");
    assert!(lines(&render(&mut app, W, H))[0].contains("Not found: absent"));
    repeat_search(&mut app, KeyModifiers::ALT);
    assert!(lines(&render(&mut app, W, H))[0].contains("Not found: absent"));
    key(&mut app, KeyCode::Down);
    assert!(!lines(&render(&mut app, W, H))[0].contains("Not found"));
}

#[test]
fn long_search_runs_in_the_background_and_esc_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join("big.txt")).unwrap();
    write!(&file, "{}", numbered(2000)).unwrap();
    file.set_len(1 << 30).unwrap();
    let mut app = view(dir.path(), "big.txt");

    start_search(&mut app, "absent");
    assert!(searching(&app), "the search outlives the key press");
    let status = lines(&render(&mut app, W, H))[0].clone();
    assert!(status.contains("searching… "), "{status}");
    key(&mut app, KeyCode::Down);
    assert!(searching(&app), "scrolling does not stop the search");
    assert!(lines(&render(&mut app, W, H))[1].starts_with("line 002"));

    key(&mut app, KeyCode::Esc);
    assert!(!searching(&app));
    assert!(
        matches!(app.screen(), Screen::Viewer(_)),
        "Esc only stopped the search"
    );
    assert!(lines(&render(&mut app, W, H))[0].contains("Search stopped"));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
}

#[test]
fn repeat_without_a_search_asks_for_one() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "abc\n").unwrap();
    let mut app = view(dir.path(), "a.txt");
    press(&mut app, KeyCode::F(7), KeyModifiers::SHIFT);
    assert!(lines(&render(&mut app, W, H))[0].contains("No search yet (F7)"));
}

#[test]
fn follow_mode_shows_appended_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.log");
    fs::write(&path, numbered(5)).unwrap();
    let mut app = view(dir.path(), "app.log");
    key(&mut app, KeyCode::Char('f'));
    assert!(lines(&render(&mut app, W, H))[0].contains("FOLLOW"));

    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(b"appended later\n").unwrap();
    drop(file);
    app.handle_event(AppEvent::Tick(Instant::now() + Duration::from_secs(1)));
    assert!(contains(&render(&mut app, W, H), "appended later"));

    ctrl(&mut app, 'f');
    assert!(!lines(&render(&mut app, W, H))[0].contains("FOLLOW"));
}

#[test]
fn invalid_utf8_is_marked_lossy() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("bin.dat"), b"ok \xff\xfe bytes\n").unwrap();
    let mut app = view(dir.path(), "bin.dat");
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[0].contains("lossy"), "{}", lines(&buf)[0]);
}

#[test]
fn resizing_keeps_the_viewer_usable_and_escape_returns() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.txt"), numbered(100)).unwrap();
    let mut app = view(dir.path(), "notes.txt");
    key(&mut app, KeyCode::End);
    for (w, h) in [(20, 6), (1, 1), (0, 0), (300, 80), (40, 3), (W, H)] {
        render(&mut app, w, h);
        key(&mut app, KeyCode::PageUp);
        key(&mut app, KeyCode::End);
    }
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[28].starts_with("line 100"), "{}", dump(&buf));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
    assert_eq!(cursor_name(&app), "notes.txt");
}

#[test]
fn f3_on_a_missing_file_reports_an_error() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["gone.txt"]);
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "gone.txt");
    fs::remove_file(dir.path().join("gone.txt")).unwrap();
    fkey(&mut app, 3, KeyModifiers::NONE);
    assert!(matches!(app.screen(), Screen::Panels));
    assert!(app.dialog().is_some(), "error box");
    assert!(contains(&render(&mut app, W, H), "gone.txt"));
}

#[test]
fn viewer_keys_from_the_config_rebind_viewer_commands() {
    use farm_tui::settings::LoadedConfig;
    let dir = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let path = cfg.path().join("config.toml");
    fs::write(
        &path,
        "[viewer_keys]\n\"F3\" = \"none\"\n\"ctrl+q\" = \"quit\"\n",
    )
    .unwrap();
    let loaded = LoadedConfig::from_file(path);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let mut app = app(dir.path(), dir.path());
    app.apply_config(loaded);
    goto(&mut app, "a.txt");
    fkey(&mut app, 3, KeyModifiers::NONE);
    assert!(matches!(app.screen(), Screen::Viewer(_)));
    fkey(&mut app, 3, KeyModifiers::NONE);
    assert!(matches!(app.screen(), Screen::Viewer(_)), "F3 was unbound");
    ctrl(&mut app, 'q');
    assert!(matches!(app.screen(), Screen::Panels));
}
