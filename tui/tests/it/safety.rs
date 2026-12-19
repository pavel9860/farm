//! Checkpoints, the changes list, diffs and protected folders in the app.

use crate::common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::tools::Tool;
use farm_tui::app::{App, Screen};
use farm_tui::settings::LoadedConfig;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(10);

fn fixture() -> (TempDir, PathBuf, App) {
    let tmp = crate::tmp();
    let proj = tmp.path().join("proj");
    fs::create_dir(&proj).unwrap();
    fs::write(proj.join("README.md"), "hello\n").unwrap();
    fs::write(proj.join("gone.txt"), "bye\n").unwrap();
    fs::write(proj.join("keep.txt"), "same\n").unwrap();
    let data = tmp.path().join("data");
    fs::create_dir(&data).unwrap();
    let app = app(&proj, &proj).with_data_dir(data);
    (tmp, proj, app)
}

fn take_checkpoint(app: &mut App) {
    fkey(app, 10, KeyModifiers::CONTROL);
    assert!(pump_until(app, WAIT, |a| a.tool().is_none()));
    let text = app.message().map(|m| m.text.clone()).unwrap_or_default();
    assert!(text.starts_with("Checkpoint saved"), "{text}");
}

fn list_changes(app: &mut App) {
    fkey(app, 11, KeyModifiers::CONTROL);
    assert!(pump_until(app, WAIT, |a| matches!(
        a.tool(),
        Some(Tool::Changes(_))
    )));
}

#[test]
fn changes_since_a_checkpoint_are_listed_with_their_diff() {
    let (_tmp, proj, mut app) = fixture();
    take_checkpoint(&mut app);
    fs::write(proj.join("README.md"), "hello world\n").unwrap();
    fs::remove_file(proj.join("gone.txt")).unwrap();
    fs::write(proj.join("new.txt"), "n\n").unwrap();

    list_changes(&mut app);
    let buf = render(&mut app, 100, 24);
    let text = dump(&buf);
    assert!(text.contains("modified README.md"), "{text}");
    assert!(text.contains("deleted  gone.txt"), "{text}");
    assert!(text.contains("added    new.txt"), "{text}");
    assert!(!text.contains("keep.txt"), "{text}");

    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.screen(),
        Screen::Viewer(_)
    )));
    let buf = render(&mut app, 100, 24);
    assert!(contains(&buf, "-hello"), "{}", dump(&buf));
    assert!(contains(&buf, "+hello world"), "{}", dump(&buf));

    key(&mut app, KeyCode::Esc);
    assert!(
        matches!(app.tool(), Some(Tool::Changes(_))),
        "back to the list"
    );
    key(&mut app, KeyCode::Esc);
    assert!(app.tool().is_none());
}

#[test]
fn an_unchanged_folder_reports_no_changes() {
    let (_tmp, _proj, mut app) = fixture();
    take_checkpoint(&mut app);
    fkey(&mut app, 11, KeyModifiers::CONTROL);
    assert!(pump_until(&mut app, WAIT, |a| a.tool().is_none()));
    let text = app.message().map(|m| m.text.clone()).unwrap_or_default();
    assert!(text.starts_with("No changes since"), "{text}");
}

#[test]
fn changes_without_a_checkpoint_say_how_to_take_one() {
    let (_tmp, _proj, mut app) = fixture();
    fkey(&mut app, 11, KeyModifiers::CONTROL);
    let text = app.message().map(|m| m.text.clone()).unwrap_or_default();
    assert!(text.contains("Ctrl+F10"), "{text}");
    assert!(app.tool().is_none());
}

#[test]
fn escape_cancels_a_running_checkpoint_screen() {
    let (_tmp, _proj, mut app) = fixture();
    fkey(&mut app, 10, KeyModifiers::CONTROL);
    if app.tool().is_some() {
        key(&mut app, KeyCode::Esc);
        assert!(app.tool().is_none());
    }
}

#[test]
fn diff_of_a_file_against_the_checkpoint_when_git_has_nothing() {
    let (_tmp, proj, mut app) = fixture();
    take_checkpoint(&mut app);
    fs::write(proj.join("README.md"), "hello again\n").unwrap();
    goto(&mut app, "README.md");
    fkey(&mut app, 3, KeyModifiers::ALT);
    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.screen(),
        Screen::Viewer(_)
    )));
    let buf = render(&mut app, 100, 24);
    assert!(contains(&buf, "+hello again"), "{}", dump(&buf));
}

#[test]
fn a_protected_folder_refuses_the_trash() {
    let (_tmp, proj, mut app) = fixture();
    let toml = format!("[safety]\nprotect = [{:?}]\n", proj.to_str().unwrap());
    app.apply_config(LoadedConfig::from_text(&toml, None));
    goto(&mut app, "keep.txt");
    fkey(&mut app, 8, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_some(), "a message explains the refusal");
    let buf = render(&mut app, 100, 24);
    assert!(contains(&buf, "protected"), "{}", dump(&buf));
    assert!(proj.join("keep.txt").exists());
    assert_eq!(app.tracker().active_count(), 0);
}
