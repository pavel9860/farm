//! F3 and quick view on documents and images.

mod common;
use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Screen};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const NONE: KeyModifiers = KeyModifiers::NONE;

fn docx(path: &Path, text: &str) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
    z.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    z.write_all(format!("<w:p><w:t>{text}</w:t></w:p>").as_bytes())
        .unwrap();
    z.finish().unwrap();
}

fn png(path: &Path, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
        .save(path)
        .unwrap();
}

fn text(app: &mut App) -> String {
    lines(&render(app, W, H)).join("\n")
}

#[test]
fn f3_on_a_document_opens_the_viewer_on_its_text() {
    let dir = tempfile::tempdir().unwrap();
    docx(&dir.path().join("report.docx"), "Quarterly numbers");
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "report.docx");
    fkey(&mut app, 3, NONE);
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| matches!(
        a.screen(),
        Screen::Viewer(_)
    )));
    let t = text(&mut app);
    assert!(
        t.contains("Quarterly numbers") && t.contains("report.docx"),
        "{t}"
    );
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
}

#[test]
fn a_document_without_text_shows_an_error_not_a_blank_viewer() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("broken.docx"), b"not a zip").unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "broken.docx");
    fkey(&mut app, 3, NONE);
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| a
        .dialog()
        .is_some()));
    assert!(matches!(app.screen(), Screen::Panels));
}

#[test]
fn quick_view_shows_document_text() {
    let dir = tempfile::tempdir().unwrap();
    docx(&dir.path().join("a.docx"), "Preview me");
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "a.docx");
    ctrl(&mut app, 'q');
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    let mut seen = false;
    for _ in 0..200 {
        if text(&mut app).contains("Preview me") {
            seen = true;
            break;
        }
        pump_until(&mut app, Duration::from_millis(20), |_| false);
    }
    assert!(seen, "{}", text(&mut app));
}

#[test]
fn f3_on_an_image_is_full_screen_and_steps_through_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    png(&dir.path().join("a.png"), [255, 0, 0]);
    png(&dir.path().join("b.png"), [0, 255, 0]);
    fs::write(dir.path().join("c.txt"), "x").unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "a.png");
    fkey(&mut app, 3, NONE);
    assert!(matches!(app.screen(), Screen::Image(_)));
    let t = text(&mut app);
    assert!(t.contains("a.png") && t.contains("1/2"), "{t}");
    key(&mut app, KeyCode::Char(' '));
    assert!(text(&mut app).contains("b.png") && text(&mut app).contains("2/2"));
    key(&mut app, KeyCode::Char(' '));
    assert!(text(&mut app).contains("1/2"), "wraps around");
    key(&mut app, KeyCode::Backspace);
    assert!(text(&mut app).contains("2/2"));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
}

#[test]
fn a_broken_image_reports_instead_of_crashing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("bad.png"), b"\x89PNG garbage").unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "bad.png");
    fkey(&mut app, 3, NONE);
    let mut shown = String::new();
    for _ in 0..200 {
        shown = text(&mut app);
        if shown.contains("cannot show image") {
            break;
        }
        pump_until(&mut app, Duration::from_millis(20), |_| false);
    }
    assert!(shown.contains("cannot show image"), "{shown}");
}
