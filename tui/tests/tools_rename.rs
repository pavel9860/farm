//! Multi-rename (Ctrl+M) and rename in $EDITOR (Ctrl+Shift+M) through
//! app events, and rendering of the preview.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::App;
use farm_tui::app::dialog::Dialog;
use farm_tui::app::tools::Tool;
use farm_tui::app::tools::rename::RenameDialog;
use farm_tui::event::{AppEvent, Effect};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CTRL: KeyModifiers = KeyModifiers::CONTROL;

/// Ticks until `done` holds; returns every effect produced on the way.
fn tick_until(app: &mut App, done: impl Fn(&App) -> bool) -> Vec<Effect> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut effects = Vec::new();
    while !done(app) {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(5));
        effects.extend(app.handle_event(AppEvent::Tick(Instant::now())));
    }
    effects
}

fn dialog(app: &App) -> &RenameDialog {
    match app.tool() {
        Some(Tool::Rename(d)) => d,
        _ => panic!("the rename dialog is not open"),
    }
}

fn new_names(app: &App) -> Vec<String> {
    dialog(app)
        .plan()
        .items
        .iter()
        .map(|(_, n)| n.to_string_lossy().into_owned())
        .collect()
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn backspaces(app: &mut App, n: usize) {
    for _ in 0..n {
        key(app, KeyCode::Backspace);
    }
}

fn select_all(app: &mut App) {
    key(app, KeyCode::Char('*'));
}

fn fixture(names: &[&str]) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), names);
    let app = app(dir.path(), dir.path());
    (dir, app)
}

#[test]
fn preview_follows_typing_and_apply_renames() {
    let (dir, mut app) = fixture(&["b.txt", "a.txt", "c.md"]);
    select_all(&mut app);
    goto(&mut app, "b.txt");
    ctrl(&mut app, 'm');
    assert_eq!(
        new_names(&app),
        ["a.txt", "b.txt", "c.md"],
        "identity at first"
    );
    backspaces(&mut app, "[N].[E]".len());
    type_text(&mut app, "x[C:2]");
    assert_eq!(new_names(&app), ["x01", "x02", "x03"]);
    type_text(&mut app, ".[E]");
    assert_eq!(new_names(&app), ["x01.txt", "x02.txt", "x03.md"]);
    // Search and replace, then the case choice.
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "X0");
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "file-");
    assert_eq!(new_names(&app), ["file-1.txt", "file-2.txt", "file-3.md"]);
    for _ in 0..3 {
        key(&mut app, KeyCode::Tab);
    }
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(new_names(&app), ["FILE-1.TXT", "FILE-2.TXT", "FILE-3.MD"]);

    let effects = press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(effects.is_empty());
    let effects = tick_until(&mut app, |a| a.tool().is_none());
    assert_eq!(
        listing(dir.path()),
        ["FILE-1.TXT", "FILE-2.TXT", "FILE-3.MD"]
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("FILE-2.TXT")).unwrap(),
        "b.txt"
    );
    assert_eq!(
        cursor_name(&app),
        "FILE-2.TXT",
        "the cursor follows its file"
    );
    assert_eq!(app.active_panel().selected_count(), 0);
    let pairs: Vec<(PathBuf, PathBuf)> = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Renamed { pairs } => Some(pairs),
            _ => None,
        })
        .expect("a Renamed effect");
    assert_eq!(pairs.len(), 3);
    assert!(pairs.contains(&(dir.path().join("a.txt"), dir.path().join("FILE-1.TXT"))));
    assert!(app.message().unwrap().text.contains("Renamed 3"));
}

#[test]
fn problems_refuse_enter() {
    let (dir, mut app) = fixture(&["a.txt", "b.txt", "taken"]);
    goto(&mut app, "a.txt");
    key(&mut app, KeyCode::Insert);
    key(&mut app, KeyCode::Insert);
    ctrl(&mut app, 'm');
    backspaces(&mut app, 10);
    type_text(&mut app, "same");
    assert!(dialog(&app).plan().is_blocked());
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_some(), "still open");
    assert!(dialog(&app).notice().unwrap().contains("problem"));
    backspaces(&mut app, 4);
    type_text(&mut app, "taken");
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_some(), "an existing name is a problem too");
    backspaces(&mut app, 5);
    type_text(&mut app, "[N]");
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "[");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    assert!(dialog(&app).plan().is_blocked(), "invalid regex");
    key(&mut app, KeyCode::Esc);
    assert!(app.tool().is_none());
    assert_eq!(listing(dir.path()), ["a.txt", "b.txt", "taken"]);
}

#[test]
fn counter_fields_must_be_numbers() {
    let (_dir, mut app) = fixture(&["a"]);
    goto(&mut app, "a");
    ctrl(&mut app, 'm');
    for _ in 0..6 {
        key(&mut app, KeyCode::Tab);
    }
    type_text(&mut app, "x");
    assert!(dialog(&app).rule_error().is_some());
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_some());
}

#[test]
fn opens_from_the_commands_menu() {
    let (_dir, mut app) = fixture(&["a"]);
    goto(&mut app, "a");
    fkey(&mut app, 9, KeyModifiers::NONE);
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.dialog(), Some(Dialog::Menu(m)) if m.title == "Commands"));
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.tool(), Some(Tool::Rename(_))));
}

/// Starts an editor rename and returns the file the editor would edit.
fn start_editor(app: &mut App) -> PathBuf {
    let effects = press(app, KeyCode::Char('M'), CTRL | KeyModifiers::SHIFT);
    match effects.as_slice() {
        [Effect::Edit { path, .. }] => path.clone(),
        other => panic!("expected an Edit effect, got {other:?}"),
    }
}

#[test]
fn editor_rename_flow() {
    let (dir, mut app) = fixture(&["one", "two", "three"]);
    select_all(&mut app);
    let file = start_editor(&mut app);
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\nthree\ntwo\n");
    fs::write(&file, "uno\n\nthree\ndos\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    assert!(!file.exists(), "the temporary file is removed");
    assert_eq!(new_names(&app), ["uno", "three", "dos"]);
    assert!(dialog(&app).fields().is_none());
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, |a| a.tool().is_none());
    assert_eq!(listing(dir.path()), ["dos", "three", "uno"]);
}

#[test]
fn editor_rename_needs_one_line_per_name() {
    let (dir, mut app) = fixture(&["one", "two"]);
    select_all(&mut app);
    let file = start_editor(&mut app);
    fs::write(&file, "only\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    assert!(app.tool().is_none());
    assert!(matches!(app.dialog(), Some(Dialog::Message(m)) if m.lines[0].contains("expected 2")));
    assert_eq!(listing(dir.path()), ["one", "two"]);
    assert!(!file.exists());
}

#[test]
fn editor_rename_without_changes_does_nothing() {
    let (dir, mut app) = fixture(&["one", "two"]);
    select_all(&mut app);
    let _file = start_editor(&mut app);
    app.handle_event(AppEvent::Resumed);
    assert!(app.tool().is_none());
    assert!(app.message().unwrap().text.contains("No names"));
    assert_eq!(listing(dir.path()), ["one", "two"]);
}

#[test]
fn editor_rename_swaps_names() {
    let (dir, mut app) = fixture(&["left", "right"]);
    select_all(&mut app);
    let file = start_editor(&mut app);
    fs::write(&file, "right\nleft\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, |a| a.tool().is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join("left")).unwrap(),
        "right"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("right")).unwrap(),
        "left"
    );
}

fn render_rename(w: u16, h: u16) -> Vec<String> {
    let long = format!("{}.txt", "a-very-long-file-name-".repeat(4));
    let (_dir, mut app) = fixture(&[long.as_str(), "short.md", "x"]);
    select_all(&mut app);
    ctrl(&mut app, 'm');
    backspaces(&mut app, 10);
    type_text(&mut app, "[N]-renamed.[E]");
    lines(&render(&mut app, w, h))
}

#[test]
fn preview_renders_at_80x24() {
    let rows = render_rename(80, 24);
    let text = rows.join("\n");
    assert!(text.contains("Multi-rename: 3 item(s)"), "{text}");
    assert!(text.contains("Template"));
    assert!(text.contains("Old name"));
    assert!(text.contains("short.md"));
    assert!(text.contains("short-renamed.md"));
    assert!(text.contains("x-renamed"));
    assert!(text.contains('…'), "long names are truncated:\n{text}");
    assert!(text.contains("3 item(s) will be renamed"));
    assert!(
        rows.iter()
            .all(|r| unicode_width::UnicodeWidthStr::width(r.as_str()) <= 80)
    );
}

#[test]
fn preview_renders_in_tiny_terminals() {
    for (w, h) in [(30, 8), (20, 4), (5, 2), (1, 1)] {
        let rows = render_rename(w, h);
        assert_eq!(rows.len(), usize::from(h));
    }
    let rows = render_rename(30, 8);
    assert!(
        rows.join("\n").contains("Multi-rename"),
        "{}",
        rows.join("\n")
    );
}

#[test]
fn problem_rows_are_marked_in_the_preview() {
    let (_dir, mut app) = fixture(&["a", "b"]);
    select_all(&mut app);
    ctrl(&mut app, 'm');
    backspaces(&mut app, 10);
    type_text(&mut app, "same");
    let text = lines(&render(&mut app, 100, 20)).join("\n");
    assert!(text.contains("same new name as item 2"), "{text}");
    assert!(text.contains("2 problem(s)"), "{text}");
}

#[test]
fn ctrl_z_undoes_a_multi_rename() {
    let (dir, mut app) = fixture(&["a.txt", "b.txt"]);
    select_all(&mut app);
    ctrl(&mut app, 'm');
    backspaces(&mut app, "[N].[E]".len());
    type_text(&mut app, "[N]-new.[E]");
    assert_eq!(new_names(&app), ["a-new.txt", "b-new.txt"]);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    tick_until(&mut app, |a| a.tool().is_none());
    assert_eq!(listing(dir.path()), ["a-new.txt", "b-new.txt"]);
    assert_eq!(app.undo_journal().len(), 1, "the batch is undoable");

    ctrl(&mut app, 'z');
    assert!(pump_until(&mut app, Duration::from_secs(10), |a| {
        a.tracker().active_count() == 0
    }));

    assert_eq!(listing(dir.path()), ["a.txt", "b.txt"]);
    assert_eq!(
        fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "b.txt"
    );
}
