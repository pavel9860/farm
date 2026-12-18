//! Archives in the panels: opening one as a folder, moving around and
//! leaving onto it, nested archives, viewing and quick view, refusing
//! changes, extracting with F5 and creating archives with Shift+F1.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::dialog::Dialog;
use farm_tui::app::{App, Screen};
use farm_tui::event::AppEvent;
use std::fs;
use std::io::Write;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

fn zip_bytes(files: &[(&str, &str)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, data) in files {
        if let Some(dir) = name.strip_suffix('/') {
            w.add_directory(dir, opts).unwrap();
        } else {
            w.start_file(*name, opts).unwrap();
            w.write_all(data.as_bytes()).unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

fn sample_zip() -> Vec<u8> {
    zip_bytes(&[
        ("docs/", ""),
        ("docs/readme.txt", "hello archive"),
        ("top.txt", "top level"),
    ])
}

fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut b = tar::Builder::new(enc);
    for (name, data) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, name, *data).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

fn names(app: &App, i: usize) -> Vec<String> {
    app.panel(i).entries().map(|e| e.name.clone()).collect()
}

/// Enter on `name`, waiting until the active panel shows the archive.
fn enter_archive(app: &mut App, name: &str) {
    goto(app, name);
    let depth = archive_title(app).matches(":/").count();
    key(app, KeyCode::Enter);
    assert!(
        pump_until(app, WAIT, |a| archive_title(a).matches(":/").count()
            > depth),
        "{name} did not open: {:?}",
        app.dialog().map(message)
    );
}

fn archive_title(app: &App) -> String {
    app.active_panel().location().to_string()
}

fn message(d: &Dialog) -> String {
    match d {
        Dialog::Message(m) => m.lines.join(" "),
        Dialog::Form(f) => format!("form: {}", f.text(0)),
        _ => "other dialog".into(),
    }
}

fn setup() -> (tempfile::TempDir, tempfile::TempDir, App) {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    fs::write(left.path().join("pack.zip"), sample_zip()).unwrap();
    fs::write(left.path().join("other.txt"), "other").unwrap();
    let app = app(left.path(), right.path());
    (left, right, app)
}

#[test]
fn enter_navigate_and_leave_onto_the_archive() {
    let (left, _right, mut app) = setup();
    enter_archive(&mut app, "pack.zip");
    assert!(app.active_panel().is_archive());
    assert_eq!(names(&app, 0), ["..", "docs", "top.txt"]);
    let archive = left.path().join("pack.zip");
    assert_eq!(archive_title(&app), format!("{}:/", archive.display()));
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "pack.zip:/"), "{}", dump(&buf));

    goto(&mut app, "docs");
    key(&mut app, KeyCode::Enter);
    assert_eq!(names(&app, 0), ["..", "readme.txt"]);
    assert!(contains(&render(&mut app, W, H), "pack.zip:/docs"));
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert_eq!(cursor_name(&app), "docs");
    press(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
    assert!(!app.active_panel().is_archive());
    assert_eq!(cursor_name(&app), "pack.zip");
    assert_eq!(app.watched_dirs()[0], app.active_panel().cwd());
}

#[test]
fn ctrl_pgdn_opens_any_file_and_explains_what_is_not_an_archive() {
    let (left, _right, mut app) = setup();
    fs::rename(left.path().join("pack.zip"), left.path().join("data.bin")).unwrap();
    ctrl(&mut app, 'r');
    goto(&mut app, "data.bin");
    press(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
    assert!(pump_until(&mut app, WAIT, |a| a
        .active_panel()
        .is_archive()));
    assert_eq!(names(&app, 0), ["..", "docs", "top.txt"]);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);

    goto(&mut app, "other.txt");
    press(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
    assert!(pump_until(&mut app, WAIT, |a| a.dialog().is_some()));
    let text = message(app.dialog().unwrap());
    assert!(
        text.contains("other.txt") && text.contains("not an archive"),
        "{text}"
    );
    assert!(!app.active_panel().is_archive());
}

#[test]
fn changes_inside_and_into_archives_are_refused() {
    let (left, right, mut app) = setup();
    enter_archive(&mut app, "pack.zip");
    goto(&mut app, "top.txt");
    for (code, mods) in [
        (KeyCode::F(6), KeyModifiers::NONE),
        (KeyCode::F(6), KeyModifiers::SHIFT),
        (KeyCode::F(8), KeyModifiers::NONE),
        (KeyCode::F(8), KeyModifiers::SHIFT),
        (KeyCode::F(7), KeyModifiers::NONE),
        (KeyCode::F(4), KeyModifiers::NONE),
        (KeyCode::F(5), KeyModifiers::SHIFT),
    ] {
        let fx = press(&mut app, code, mods);
        assert!(fx.is_empty(), "{code:?} {mods:?}: {fx:?}");
        let text = app.dialog().map(message).unwrap_or_default();
        assert!(text.contains("read-only"), "{code:?} {mods:?}: {text:?}");
        key(&mut app, KeyCode::Esc);
        assert!(app.dialog().is_none());
    }
    // Copying from the other panel into the archive.
    fs::write(right.path().join("new.txt"), "new").unwrap();
    key(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    goto(&mut app, "new.txt");
    for n in [5, 6] {
        fkey(&mut app, n, KeyModifiers::NONE);
        let text = app.dialog().map(message).unwrap_or_default();
        assert!(text.contains("into an archive"), "F{n}: {text:?}");
        key(&mut app, KeyCode::Esc);
    }
    assert_eq!(
        fs::read(left.path().join("pack.zip")).unwrap(),
        sample_zip()
    );
    assert!(right.path().join("new.txt").exists());
}

#[test]
fn f5_extracts_to_the_other_panel() {
    let (_left, right, mut app) = setup();
    enter_archive(&mut app, "pack.zip");
    goto(&mut app, "docs");
    key(&mut app, KeyCode::Insert);
    goto(&mut app, "top.txt");
    key(&mut app, KeyCode::Insert);
    fkey(&mut app, 5, KeyModifiers::NONE);
    let text = app.dialog().map(message).unwrap_or_default();
    let right_dir = app.panel(1).cwd().display().to_string();
    assert!(text.starts_with(&format!("form: {right_dir}")), "{text}");
    key(&mut app, KeyCode::Enter);
    let target = right.path().join("docs/readme.txt");
    assert!(pump_until(&mut app, WAIT, |a| a.tracker().active_count()
        == 0
        && target.exists()));
    assert_eq!(fs::read_to_string(target).unwrap(), "hello archive");
    assert_eq!(
        fs::read_to_string(right.path().join("top.txt")).unwrap(),
        "top level"
    );
    assert!(names(&app, 1).contains(&"docs".to_owned()));
    assert_eq!(app.active_panel().selected_count(), 0);
}

#[test]
fn f3_views_and_quick_view_previews_entries() {
    let (_left, _right, mut app) = setup();
    enter_archive(&mut app, "pack.zip");
    goto(&mut app, "top.txt");
    fkey(&mut app, 3, KeyModifiers::NONE);
    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.screen(),
        Screen::Viewer(_)
    )));
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "top level"), "{}", dump(&buf));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));

    ctrl(&mut app, 'q');
    assert!(app.quick_view().is_some());
    let deadline = std::time::Instant::now() + WAIT;
    while !contains(&render(&mut app, W, H), "top level") {
        assert!(std::time::Instant::now() < deadline, "no preview");
        std::thread::sleep(Duration::from_millis(10));
        app.handle_event(AppEvent::Tick(std::time::Instant::now()));
    }
    goto(&mut app, "docs");
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Folder: docs"), "{}", dump(&buf));
    assert!(contains(&buf, "1 items"), "{}", dump(&buf));
}

#[test]
fn nested_archives_open_and_esc_cancels_a_read() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let inner = sample_zip();
    fs::write(
        left.path().join("outer.tar.gz"),
        tar_gz(&[("in.zip", &inner), ("note.txt", b"note")]),
    )
    .unwrap();
    let big: Vec<u8> = (0..(24u32 << 20)).map(|i| (i % 251) as u8).collect();
    fs::write(left.path().join("big.tar.gz"), tar_gz(&[("big.bin", &big)])).unwrap();
    let mut app = app(left.path(), right.path());

    goto(&mut app, "big.tar.gz");
    key(&mut app, KeyCode::Enter);
    assert!(app.archive_busy());
    key(&mut app, KeyCode::Esc);
    assert!(!app.archive_busy());
    assert_eq!(app.message().map(|m| m.text.as_str()), Some("Cancelled"));
    pump_until(&mut app, Duration::from_millis(300), |_| false);
    assert!(!app.active_panel().is_archive());

    enter_archive(&mut app, "outer.tar.gz");
    enter_archive(&mut app, "in.zip");
    let outer = left.path().join("outer.tar.gz");
    assert_eq!(
        archive_title(&app),
        format!("{}:/in.zip:/", outer.display())
    );
    assert_eq!(names(&app, 0), ["..", "docs", "top.txt"]);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert_eq!(archive_title(&app), format!("{}:/", outer.display()));
    assert_eq!(cursor_name(&app), "in.zip");
}

#[test]
fn shift_f1_adds_the_selection_to_a_new_archive() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    populate(
        left.path(),
        &["proj/", "proj/a.txt", "proj/sub/", "proj/sub/b.txt"],
    );
    let mut app = app(left.path(), right.path());
    goto(&mut app, "proj");
    fkey(&mut app, 1, KeyModifiers::SHIFT);
    let expected = app.panel(1).cwd().join("proj.zip");
    let text = app.dialog().map(message).unwrap_or_default();
    assert_eq!(text, format!("form: {}", expected.display()));
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| a.tracker().active_count()
        == 0
        && expected.exists()));

    // Another format: drop the suffix and pick tar.zst.
    fkey(&mut app, 1, KeyModifiers::SHIFT);
    for _ in 0..4 {
        key(&mut app, KeyCode::Backspace);
    }
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    let zst = app.panel(1).cwd().join("proj.tar.zst");
    assert!(pump_until(&mut app, WAIT, |a| a.tracker().active_count()
        == 0
        && zst.exists()));

    // An existing name is refused, nothing is replaced.
    fkey(&mut app, 1, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Enter);
    let text = app.dialog().map(message).unwrap_or_default();
    assert!(text.contains("already exists"), "{text}");
    key(&mut app, KeyCode::Esc);

    // Both archives read back.
    key(&mut app, KeyCode::Tab);
    for name in ["proj.zip", "proj.tar.zst"] {
        enter_archive(&mut app, name);
        assert_eq!(names(&app, 1), ["..", "proj"]);
        goto(&mut app, "proj");
        key(&mut app, KeyCode::Enter);
        assert_eq!(names(&app, 1), ["..", "sub", "a.txt"]);
        press(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
        press(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
        assert!(!app.active_panel().is_archive());
    }
}
