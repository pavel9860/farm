//! Rendering tests on ratatui's TestBackend: panel layout, styles,
//! width-safe truncation, and dialogs at tiny sizes and across resizes.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::jobs::{JobEvent, JobId};
use farm_tui::app::{App, AppConfig};
use farm_tui::event::AppEvent;
use farm_tui::theme::{ColorMode, Theme};
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;
use std::fs;
use std::path::Path;

const NONE: KeyModifiers = KeyModifiers::NONE;

fn row_of(buf: &Buffer, needle: &str) -> Option<usize> {
    lines(buf).iter().position(|l| l.contains(needle))
}

fn cell_x(buf: &Buffer, y: usize, needle: &str) -> Option<u16> {
    let line = &lines(buf)[y];
    let byte = line.find(needle)?;
    Some(unicode_width::UnicodeWidthStr::width(&line[..byte]) as u16)
}

#[test]
fn full_view_has_a_header_and_dir_markers() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["docs/", "file.txt"]);
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("docs"), dir.path().join("link")).unwrap();
    let mut app = app(dir.path(), dir.path());
    let buf = render(&mut app, W, H);
    let header = &lines(&buf)[1];
    for column in ["Name", "Size", "Date"] {
        assert!(header.contains(column), "{header}");
    }
    let docs = &lines(&buf)[row_of(&buf, "docs").unwrap()];
    assert!(docs.contains("<DIR>"), "{docs}");
    #[cfg(unix)]
    assert!(lines(&buf)[row_of(&buf, "link ").unwrap()].contains("<LINK>"));
    assert!(contains(&buf, "<UP>"));

    ctrl(&mut app, '4');
    let buf = render(&mut app, W, H);
    assert!(lines(&buf)[1].contains("Perm"));
    ctrl(&mut app, '3');
    let buf = render(&mut app, W, H);
    assert!(!lines(&buf)[1][..W as usize / 2].contains("Date"));
}

#[test]
fn brief_view_fills_three_columns_top_to_bottom() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..50).map(|i| format!("f{i:02}")).collect();
    populate(
        dir.path(),
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut app = app(dir.path(), dir.path());
    ctrl(&mut app, '1');
    let buf = render(&mut app, W, H);
    // 30 rows: 2 bars, frame (2), header, separator, info -> 23 list rows.
    let first = row_of(&buf, "..").unwrap();
    assert_eq!(row_of(&buf, "f21"), Some(first + 23 - 1));
    assert_eq!(
        row_of(&buf, "f22"),
        Some(first),
        "second column starts at the top"
    );
    assert_eq!(
        row_of(&buf, "f45"),
        Some(first),
        "third column starts at the top"
    );
    let x1 = cell_x(&buf, first, "f22").unwrap();
    let x2 = cell_x(&buf, first, "f45").unwrap();
    assert!(x1 > 10 && x2 > x1 && x2 < W / 2, "{x1} {x2}");
    let header = &lines(&buf)[1];
    let left: String = header.chars().take(W as usize / 2).collect();
    assert_eq!(
        left.matches("Name").count(),
        3,
        "one header per brief column"
    );
}

#[test]
fn cursor_selection_and_info_line_are_styled() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["one.txt", "two.txt", "three.txt"]);
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "one.txt");
    key(&mut app, KeyCode::Insert);
    key(&mut app, KeyCode::Insert);
    key(&mut app, KeyCode::Up);
    let buf = render(&mut app, W, H);
    let theme = Theme::darcula();
    let y = row_of(&buf, "one.txt").unwrap() as u16;
    let selected = &buf[(1, y)];
    assert_eq!(selected.fg, theme.accent);
    assert!(selected.modifier.contains(Modifier::BOLD));
    let plain = &buf[(1, row_of(&buf, "two.txt").unwrap() as u16)];
    assert!(!plain.modifier.contains(Modifier::BOLD));
    let cursor_y = row_of(&buf, "three.txt").unwrap() as u16;
    let cursor = &buf[(1, cursor_y)];
    assert_eq!(cursor.bg, theme.selected_bg);
    assert!(
        cursor.modifier.contains(Modifier::BOLD),
        "selected under the cursor"
    );
    let inactive = &buf[(W / 2 + 1, cursor_y)];
    assert_ne!(
        inactive.bg, theme.selected_bg,
        "no cursor bar in the inactive panel"
    );
    assert!(contains(&buf, "2 selected, 16"), "{}", dump(&buf));
}

#[test]
fn monochrome_uses_reverse_video_for_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["x"]);
    let mut app = App::new(AppConfig {
        left: dir.path().to_path_buf(),
        right: dir.path().to_path_buf(),
        theme: 0,
        color: ColorMode::Monochrome,
        home: None,
        size: (W, H),
    })
    .unwrap();
    let buf = render(&mut app, W, H);
    let y = row_of(&buf, "..").unwrap() as u16;
    assert!(buf[(1, y)].modifier.contains(Modifier::REVERSED));
    assert_eq!(buf[(1, y)].bg, ratatui::style::Color::Reset);
}

#[test]
fn wide_names_never_break_the_layout() {
    let dir = tempfile::tempdir().unwrap();
    populate(
        dir.path(),
        &[
            "日本語のとても長いファイル名ですよこれは本当に長い.txt",
            "emoji-👨‍👩‍👧-family-name-that-is-quite-long-indeed.txt",
            "mixed中文and english words in one long file name.md",
        ],
    );
    let mut app = app(dir.path(), dir.path());
    for mode in ['1', '2', '3', '4'] {
        ctrl(&mut app, mode);
        for width in [100u16, 79, 45] {
            let buf = render(&mut app, width, H);
            let stacked = width < 80;
            let right_edge = if stacked { width - 1 } else { width / 2 - 1 };
            // Frame rows above each panel's separator line.
            let rows = if stacked { 1..10 } else { 1..24 };
            for y in rows {
                assert_eq!(
                    buf[(right_edge, y)].symbol(),
                    "║",
                    "row {y} at width {width}, mode {mode}:\n{}",
                    dump(&buf)
                );
            }
        }
    }
}

#[test]
fn titles_are_truncated_from_the_left() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir
        .path()
        .join("a-rather-long-directory-name/and-another-long-one/最後のフォルダ");
    fs::create_dir_all(&deep).unwrap();
    let mut app = app(&deep, &deep);
    let buf = render(&mut app, 40, 20);
    let top = &lines(&buf)[0];
    assert!(top.contains("…"), "{top}");
    assert!(top.contains("最後のフォルダ"), "{top}");
    assert!(top.starts_with('╔') && top.ends_with('╗'), "{top}");
}

/// Puts the app into a state with one kind of dialog open.
type Opener = Box<dyn Fn(&mut App)>;

fn dialog_openers(file: &Path) -> Vec<Opener> {
    let file = file.to_path_buf();
    vec![
        Box::new(|a| {
            fkey(a, 7, NONE);
        }),
        Box::new(|a| {
            goto(a, "file.txt");
            fkey(a, 5, NONE);
        }),
        Box::new(|a| {
            goto(a, "file.txt");
            fkey(a, 8, KeyModifiers::SHIFT);
        }),
        Box::new(|a| {
            fkey(a, 9, NONE);
        }),
        Box::new(|a| {
            fkey(a, 2, NONE);
        }),
        Box::new(|a| {
            fkey(a, 7, KeyModifiers::ALT);
        }),
        Box::new(|a| {
            fkey(a, 10, NONE);
        }),
        Box::new(move |a| {
            a.handle_event(AppEvent::Job(JobEvent::Conflict {
                id: JobId(5),
                src: file.clone(),
                dest: file.clone(),
                src_size: 12_345,
                src_modified: None,
                dest_size: 1,
                dest_modified: None,
            }));
        }),
        Box::new(|a| {
            a.handle_event(AppEvent::Job(JobEvent::Error {
                id: JobId(6),
                path: "/some/very/long/path/that/will/not/fit".into(),
                message: "a long error message that has to wrap over several lines".into(),
            }));
        }),
        Box::new(|a| {
            goto(a, "file.txt");
            fkey(a, 3, NONE);
            fkey(a, 7, NONE);
        }),
    ]
}

#[test]
fn every_dialog_renders_at_tiny_sizes_and_survives_resizes() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["file.txt", "sub/"]);
    let openers = dialog_openers(&dir.path().join("file.txt"));
    for (n, open) in openers.iter().enumerate() {
        let mut app = app(dir.path(), dir.path());
        open(&mut app);
        assert!(app.dialog().is_some(), "dialog {n} opened");
        for (w, h) in [
            (100, 30),
            (20, 6),
            (1, 1),
            (3, 2),
            (20, 6),
            (200, 60),
            (12, 40),
        ] {
            let buf = render(&mut app, w, h);
            if (w, h) == (20, 6) {
                let text = dump(&buf);
                assert!(
                    text.contains('╔') && text.contains('╝'),
                    "dialog {n}:\n{text}"
                );
            }
        }
        key(&mut app, KeyCode::Esc);
        render(&mut app, 20, 6);
    }
}

#[test]
fn screens_render_at_tiny_sizes() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["file.txt", "sub/"]);
    let mut app = app(dir.path(), dir.path());
    for opener in [1u8, 12] {
        fkey(&mut app, opener, NONE);
        for (w, h) in [(20, 6), (1, 1), (100, 30)] {
            render(&mut app, w, h);
        }
        key(&mut app, KeyCode::Esc);
    }
    ctrl(&mut app, 'q');
    ctrl(&mut app, 'p');
    for (w, h) in [(20, 6), (2, 2), (100, 30)] {
        render(&mut app, w, h);
    }
    alt(&mut app, 'f');
    let buf = render(&mut app, 30, 6);
    assert!(contains(&buf, "Search: f"), "{}", dump(&buf));
}

#[test]
fn status_line_shows_messages() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["sub/", "sub/x"]);
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "sub");
    fkey(&mut app, 3, NONE);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.sizes_computing() {
        assert!(std::time::Instant::now() < deadline, "sizes never arrived");
        std::thread::sleep(std::time::Duration::from_millis(2));
        app.handle_event(AppEvent::Tick(std::time::Instant::now()));
    }
    let buf = render(&mut app, W, H);
    assert_eq!(
        row_of(&buf, "sub: 5 in 1 files"),
        Some(usize::from(H) - 2),
        "{}",
        dump(&buf)
    );
}

#[test]
fn command_line_shows_the_prompt_and_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path(), dir.path());
    type_text(&mut app, "make test");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(W, H)).unwrap();
    terminal
        .draw(|f| farm_tui::ui::render(f, &mut app))
        .unwrap();
    let buf = terminal.backend().buffer().clone();
    let line = &lines(&buf)[usize::from(H) - 1];
    // A long working directory is cut from the left, so compare the end.
    let shown = line.trim_end();
    assert!(shown.ends_with("> make test"), "{line}");
    let cursor = terminal.get_cursor_position().unwrap();
    assert_eq!(cursor.y, H - 1);
    assert_eq!(cursor.x as usize, shown.chars().count());
}
