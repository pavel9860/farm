//! Adversarial tests for undo: batch renames with chains and cycles, and
//! trash records that changed after the item was trashed.

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, JobReport, JobSpec};
use farm_core::rename::rename_all;
use farm_core::undo::{UndoBatch, UndoOp};
use jobs_common::*;
use std::fs;
use std::path::PathBuf;

fn undo(ops: Vec<UndoOp>) -> JobReport {
    let batch = UndoBatch {
        label: "test".into(),
        ops,
    };
    run_ok(JobSpec::Undo { batch }, ConflictPolicy::Overwrite)
}

fn renamed(pairs: Vec<(PathBuf, PathBuf)>) -> Vec<UndoOp> {
    pairs
        .into_iter()
        .map(|(from, to)| UndoOp::Renamed { from, to })
        .collect()
}

#[test]
fn undo_of_a_batch_rename_swap_restores_both_names() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a, b"A");
    write(&b, b"B");
    let done = rename_all(&[(a.clone(), b.clone()), (b.clone(), a.clone())]).unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"B");

    let report = undo(renamed(done));

    assert!(
        report.errors.is_empty() && report.undo.is_empty(),
        "{report:?}"
    );
    assert_eq!(fs::read(&a).unwrap(), b"A");
    assert_eq!(fs::read(&b).unwrap(), b"B");
    assert_eq!(names(tmp.path()), ["a", "b"]);
}

#[test]
fn undo_of_a_batch_rename_chain_restores_every_name() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        tmp.path().join("a"),
        tmp.path().join("b"),
        tmp.path().join("c"),
    );
    write(&a, b"A");
    write(&b, b"B");
    let done = rename_all(&[(a.clone(), b.clone()), (b.clone(), c.clone())]).unwrap();
    assert_eq!(names(tmp.path()), ["b", "c"]);

    let report = undo(renamed(done));

    assert!(
        report.errors.is_empty() && report.undo.is_empty(),
        "{report:?}"
    );
    assert_eq!(fs::read(&a).unwrap(), b"A");
    assert_eq!(fs::read(&b).unwrap(), b"B");
    assert_eq!(names(tmp.path()), ["a", "b"]);
}

#[test]
fn undo_of_a_batch_rename_never_replaces_a_newcomer() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        tmp.path().join("a"),
        tmp.path().join("b"),
        tmp.path().join("c"),
    );
    write(&a, b"A");
    write(&b, b"B");
    let done = rename_all(&[(a.clone(), b.clone()), (b.clone(), c.clone())]).unwrap();
    // Someone creates `a` again after the rename.
    write(&a, b"newcomer");

    let report = undo(renamed(done.clone()));

    assert!(!report.errors.is_empty(), "{report:?}");
    assert_eq!(report.undo, renamed(done), "every step stays undoable");
    assert_eq!(fs::read(&a).unwrap(), b"newcomer");
    assert_eq!(fs::read(&b).unwrap(), b"A");
    assert_eq!(fs::read(&c).unwrap(), b"B");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn undo_of_trash_refuses_when_the_trash_record_belongs_to_another_item() {
    use farm_core::jobs::trash::trash_with_home;
    let tmp = tempfile::tempdir().unwrap();
    let trash = tmp.path().join("Trash");
    let first = tmp.path().join("one/doc.txt");
    let second = tmp.path().join("two/doc.txt");
    write(&first, b"first");
    write(&second, b"second");

    let op = trash_with_home(&first, &trash).unwrap();
    let UndoOp::Trashed {
        trashed_as,
        info_file,
        ..
    } = &op
    else {
        panic!("expected a Trashed step, got {op:?}");
    };
    // The trash is emptied by another program, then a different item with
    // the same name is trashed and takes over the same names.
    fs::remove_file(trashed_as).unwrap();
    fs::remove_file(info_file.as_ref().unwrap()).unwrap();
    let other = trash_with_home(&second, &trash).unwrap();
    let UndoOp::Trashed {
        trashed_as: other_as,
        ..
    } = &other
    else {
        panic!("expected a Trashed step, got {other:?}");
    };
    assert_eq!(other_as, trashed_as, "the names are reused");

    let report = undo(vec![op.clone()]);

    assert!(!report.errors.is_empty(), "{report:?}");
    assert!(!first.exists(), "the other item was not restored here");
    assert_eq!(fs::read(other_as).unwrap(), b"second");
    assert!(info_file.as_ref().unwrap().exists(), "its record is kept");
}

#[test]
fn a_step_whose_entry_is_gone_is_reported_and_dropped_not_kept_forever() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a, b"a");
    write(&b, b"b");
    let moved = run_ok(
        JobSpec::Move {
            sources: vec![a.clone(), b.clone()],
            dest: dest.clone(),
        },
        ConflictPolicy::Ask,
    );
    // The moved `a` is deleted afterwards; it cannot come back.
    fs::remove_file(dest.join("a")).unwrap();

    let report = undo(moved.undo);

    assert_eq!(fs::read(&b).unwrap(), b"b", "the possible step is undone");
    assert!(!a.exists());
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert!(
        report.undo.is_empty(),
        "an impossible step would block every older undo: {report:?}"
    );
}
