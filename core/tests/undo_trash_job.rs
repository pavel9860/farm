//! A trash job reports the steps that restore what it trashed. Kept in its
//! own test binary because it points `XDG_DATA_HOME` at a temporary home
//! trash for the whole process.
#![cfg(all(unix, not(target_os = "macos")))]

#[path = "it/jobs_common/mod.rs"]
mod jobs_common;

use farm_core::jobs::{ConflictPolicy, JobSpec};
use farm_core::undo::UndoOp;
use jobs_common::*;
use std::fs;

#[test]
fn trash_job_reports_restore_steps_that_undo_uses() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    // SAFETY: this binary has a single test, so no other thread reads the
    // environment while it is changed.
    unsafe { std::env::set_var("XDG_DATA_HOME", &data) };
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let (a, b) = (dir.join("a"), dir.join("b dir"));
    write(&a, b"a");
    write(&b.join("inner"), b"inner");

    let report = run_ok(
        JobSpec::Trash {
            paths: vec![a.clone(), b.clone()],
        },
        ConflictPolicy::Ask,
    );

    let files = data.join("Trash/files");
    let info = data.join("Trash/info");
    assert_eq!(
        report.undo,
        vec![
            UndoOp::Trashed {
                original: a.clone(),
                trashed_as: files.join("a"),
                info_file: Some(info.join("a.trashinfo")),
            },
            UndoOp::Trashed {
                original: b.clone(),
                trashed_as: files.join("b dir"),
                info_file: Some(info.join("b dir.trashinfo")),
            },
        ]
    );

    let batch = farm_core::undo::UndoBatch {
        label: "Trash 2 items".into(),
        ops: report.undo,
    };
    let back = run_ok(JobSpec::Undo { batch }, ConflictPolicy::Ask);
    assert!(back.errors.is_empty() && back.undo.is_empty(), "{back:?}");
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(fs::read(b.join("inner")).unwrap(), b"inner");
    assert!(names(&files).is_empty() && names(&info).is_empty());
}
