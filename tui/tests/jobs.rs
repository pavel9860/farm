//! File operations through the real job engine: copy and move with
//! conflict dialogs, delete, quit with running jobs, the jobs screen.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::jobs::{JobEvent, JobId};
use farm_tui::app::dialog::Dialog;
use farm_tui::app::{App, Screen};
use farm_tui::event::{AppEvent, Effect};
use std::fs;
use std::path::Path;
use std::time::Duration;

const NONE: KeyModifiers = KeyModifiers::NONE;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const WAIT: Duration = Duration::from_secs(10);

fn two_dirs() -> (tempfile::TempDir, tempfile::TempDir) {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    populate(left.path(), &["a.txt", "sub/", "sub/b.txt", "c.txt"]);
    fs::write(right.path().join("a.txt"), "old").unwrap();
    (left, right)
}

fn idle(app: &App) -> bool {
    app.tracker().active_count() == 0
}

fn conflict_open(app: &App) -> bool {
    matches!(app.dialog(), Some(Dialog::Conflict(_)))
}

fn select(app: &mut App, names: &[&str]) {
    for name in names {
        goto(app, name);
        key(app, KeyCode::Insert);
    }
}

#[test]
fn f5_copies_in_the_background_and_asks_on_conflict() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    select(&mut app, &["a.txt", "sub"]);
    fkey(&mut app, 5, NONE);
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("copy dialog expected");
    };
    assert_eq!(
        form.text(0),
        format!("{}{}", right.path().display(), std::path::MAIN_SEPARATOR)
    );
    assert_eq!(form.title, "Copy");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_none(), "submitting returns at once");
    assert_eq!(app.tracker().active_count(), 1);
    assert_eq!(app.active_panel().selected_count(), 0);

    let before = app.active_panel().cursor();
    key(&mut app, KeyCode::Up);
    assert_eq!(
        app.active_panel().cursor(),
        before - 1,
        "the panels stay usable"
    );
    assert!(pump_until(&mut app, WAIT, conflict_open), "conflict dialog");
    let Some(Dialog::Conflict(prompt)) = app.dialog() else {
        unreachable!();
    };
    assert_eq!(prompt.dest, right.path().join("a.txt"));
    assert_eq!(prompt.dest_size, 3);

    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "File exists"), "{}", dump(&buf));
    assert!(
        contains(&buf, "Copy 2 items →"),
        "status line: {}",
        dump(&buf)
    );

    key(&mut app, KeyCode::Char('o'));
    assert!(pump_until(&mut app, WAIT, idle));
    assert_eq!(
        fs::read_to_string(right.path().join("a.txt")).unwrap(),
        "a.txt"
    );
    assert!(right.path().join("sub/b.txt").is_file());
    let message = app.message().expect("summary message");
    assert!(message.text.contains("2 files"), "{}", message.text);
    assert!(
        app.panel(1).entries().any(|e| e.name == "sub"),
        "panels refreshed"
    );
}

#[test]
fn apply_to_all_answers_every_conflict_of_the_job() {
    let (left, right) = two_dirs();
    fs::write(right.path().join("c.txt"), "old c").unwrap();
    let mut app = app(left.path(), right.path());
    select(&mut app, &["a.txt", "c.txt"]);
    fkey(&mut app, 5, NONE);
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, conflict_open));
    key(&mut app, KeyCode::Char(' '));
    let Some(Dialog::Conflict(prompt)) = app.dialog() else {
        unreachable!();
    };
    assert!(prompt.apply_all);
    key(&mut app, KeyCode::Char('s'));
    assert!(pump_until(&mut app, WAIT, |a| idle(a) || conflict_open(a)));
    assert!(!conflict_open(&app), "no second question");
    assert!(pump_until(&mut app, WAIT, idle));
    assert_eq!(
        fs::read_to_string(right.path().join("a.txt")).unwrap(),
        "old"
    );
    assert_eq!(
        fs::read_to_string(right.path().join("c.txt")).unwrap(),
        "old c"
    );
}

#[test]
fn conflicts_from_parallel_jobs_queue_up() {
    let (left, right) = two_dirs();
    fs::write(right.path().join("c.txt"), "old c").unwrap();
    let mut app = app(left.path(), right.path());
    fkey(&mut app, 9, NONE);
    for _ in 0..12 {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    for name in ["a.txt", "c.txt"] {
        goto(&mut app, name);
        fkey(&mut app, 5, NONE);
        key(&mut app, KeyCode::Enter);
    }
    assert_eq!(app.tracker().active_count(), 2);
    assert!(pump_until(&mut app, WAIT, |a| conflict_open(a)
        && a.queued_prompts() == 1));
    key(&mut app, KeyCode::Char('c'));
    assert!(conflict_open(&app), "the next job's question follows");
    assert_eq!(app.queued_prompts(), 0);
    key(&mut app, KeyCode::Char('r'));
    assert!(pump_until(&mut app, WAIT, idle));
    let renamed = [
        right.path().join("a (1).txt"),
        right.path().join("c (1).txt"),
    ];
    assert_eq!(
        renamed.iter().filter(|p| p.exists()).count(),
        1,
        "one cancelled, one renamed"
    );
}

#[test]
fn f6_moves_with_the_policy_chosen_in_the_dialog() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    goto(&mut app, "a.txt");
    fkey(&mut app, 6, NONE);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Right);
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("move dialog expected");
    };
    assert_eq!(form.choice(0), 1, "Overwrite");
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, idle));
    assert!(!left.path().join("a.txt").exists());
    assert_eq!(
        fs::read_to_string(right.path().join("a.txt")).unwrap(),
        "a.txt"
    );
    assert!(app.panel(0).entries().all(|e| e.name != "a.txt"));
}

#[test]
fn shift_f5_copies_within_the_panel() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    goto(&mut app, "c.txt");
    fkey(&mut app, 5, SHIFT);
    type_text(&mut app, "-copy");
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, idle));
    assert_eq!(
        fs::read_to_string(left.path().join("c.txt-copy")).unwrap(),
        "c.txt"
    );
}

#[test]
fn shift_f8_deletes_only_after_an_explicit_confirm() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    goto(&mut app, "sub");
    fkey(&mut app, 8, SHIFT);
    let Some(Dialog::Confirm(c)) = app.dialog() else {
        panic!("confirm expected");
    };
    assert!(c.danger);
    assert_eq!(c.focus, 1, "Cancel is the default");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_none());
    assert_eq!(app.tracker().active_count(), 0);
    assert!(left.path().join("sub").exists());

    press(&mut app, KeyCode::Delete, SHIFT);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, idle));
    assert!(!left.path().join("sub").exists());
}

#[test]
fn f8_confirm_lists_count_and_size() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    select(&mut app, &["a.txt", "c.txt"]);
    fkey(&mut app, 8, NONE);
    let Some(Dialog::Confirm(c)) = app.dialog() else {
        panic!("confirm expected");
    };
    assert_eq!(c.lines[0], "Move 2 items to the trash?");
    assert_eq!(c.lines[1], "10 in files");
    assert_eq!(c.focus, 0);
    key(&mut app, KeyCode::Esc);
    assert!(app.dialog().is_none());
    assert_eq!(
        app.active_panel().selected_count(),
        2,
        "cancel keeps the selection"
    );
}

#[test]
fn f10_confirms_and_cancels_running_jobs() {
    let (left, right) = two_dirs();
    for i in 0..300 {
        fs::write(left.path().join(format!("sub/f{i}")), [0u8; 512]).unwrap();
    }
    let mut app = app(left.path(), right.path());
    goto(&mut app, "sub");
    fkey(&mut app, 5, NONE);
    key(&mut app, KeyCode::Enter);
    fkey(&mut app, 10, NONE);
    let Some(Dialog::Confirm(c)) = app.dialog() else {
        panic!("quit confirm expected");
    };
    assert!(
        c.lines
            .iter()
            .any(|l| l.contains("1 running job(s) will be cancelled"))
    );
    let fx = key(&mut app, KeyCode::Enter);
    assert_eq!(
        fx,
        vec![Effect::Quit {
            cwd: left.path().to_path_buf()
        }]
    );
    assert!(pump_until(&mut app, WAIT, idle));
}

#[test]
fn f10_without_jobs_asks_once() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    fkey(&mut app, 10, NONE);
    key(&mut app, KeyCode::Right);
    assert!(key(&mut app, KeyCode::Enter).is_empty(), "Cancel");
    fkey(&mut app, 10, NONE);
    assert!(matches!(
        key(&mut app, KeyCode::Enter).as_slice(),
        [Effect::Quit { .. }]
    ));
}

#[test]
fn f12_lists_running_jobs_and_failures() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    goto(&mut app, "a.txt");
    fkey(&mut app, 5, NONE);
    key(&mut app, KeyCode::Enter);
    fkey(&mut app, 12, NONE);
    assert!(matches!(app.screen(), Screen::Jobs { .. }));
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Copy a.txt →"), "{}", dump(&buf));
    assert!(pump_until(&mut app, WAIT, conflict_open));
    key(&mut app, KeyCode::Char('c'));
    assert!(pump_until(&mut app, WAIT, idle));
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "No running jobs."), "{}", dump(&buf));

    // Copying a directory into itself is refused and kept as a failure.
    key(&mut app, KeyCode::Esc);
    goto(&mut app, "sub");
    fkey(&mut app, 5, NONE);
    replace_input(
        &mut app,
        &left.path().join("sub/inside").display().to_string(),
    );
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, idle));
    assert_eq!(app.tracker().failed().len(), 1);
    fkey(&mut app, 12, NONE);
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Finished with errors:"), "{}", dump(&buf));
}

/// Clears the focused dialog input and types `text`.
fn replace_input(app: &mut App, text: &str) {
    key(app, KeyCode::End);
    for _ in 0..400 {
        key(app, KeyCode::Backspace);
    }
    type_text(app, text);
}

#[test]
fn job_errors_open_a_retry_dialog_and_finished_jobs_close_their_prompts() {
    let (left, right) = two_dirs();
    let mut app = app(left.path(), right.path());
    let id = JobId(77);
    app.handle_event(AppEvent::Job(JobEvent::Error {
        id,
        path: Path::new("/x/y").to_path_buf(),
        message: "Permission denied".into(),
    }));
    let Some(Dialog::JobError(p)) = app.dialog() else {
        panic!("error dialog expected");
    };
    assert_eq!(p.message, "Permission denied");
    let buf = render(&mut app, 40, 12);
    assert!(contains(&buf, "Retry"), "{}", dump(&buf));
    app.handle_event(AppEvent::Job(JobEvent::Finished {
        id,
        report: Default::default(),
    }));
    assert!(app.dialog().is_none(), "a finished job's prompt goes away");
}
