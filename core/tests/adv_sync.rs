//! Adversarial tests for folder synchronisation: the jobs must never
//! replace anything the plan did not say to replace, and must carry out
//! what the plan does say.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain

mod jobs_common;

use farm_core::compare::sync::{SyncAction, SyncDirection, plan_sync, sync_jobs};
use farm_core::compare::{CompareMode, CompareOptions, Status, compare};
use filetime::{FileTime, set_file_mtime};
use jobs_common::run_ok;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const T0: i64 = 1_700_000_000;

fn file(path: &Path, content: &[u8], mtime: i64) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
    set_file_mtime(path, FileTime::from_unix_time(mtime, 0)).unwrap();
}

fn options() -> CompareOptions {
    CompareOptions {
        mode: CompareMode::SizeTime,
        recursive: true,
    }
}

#[test]
fn a_file_that_appears_on_the_other_side_after_comparing_is_not_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
    fs::create_dir_all(&r).unwrap();
    file(&l.join("new.txt"), b"left copy", T0 + 100);
    file(&l.join("dir/inner.txt"), b"left inner", T0 + 100);
    let entries = compare(&l, &r, options(), &AtomicBool::new(false)).unwrap();
    let items = plan_sync(&entries, SyncDirection::LeftToRight, false);
    assert!(items.iter().all(|i| i.status == Status::LeftOnly));

    // Before the sync runs, someone saves files under the same names on
    // the right, with older times.
    file(&r.join("new.txt"), b"precious", T0);
    file(&r.join("dir/inner.txt"), b"precious inner", T0);
    for (spec, policy) in sync_jobs(&items, &l, &r) {
        run_ok(spec, policy);
    }

    assert_eq!(fs::read(r.join("new.txt")).unwrap(), b"precious");
    assert_eq!(
        fs::read(r.join("dir/inner.txt")).unwrap(),
        b"precious inner"
    );
}

#[test]
fn an_explicit_copy_of_the_older_side_is_carried_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
    file(&l.join("doc.txt"), b"old left", T0);
    file(&r.join("doc.txt"), b"newer right", T0 + 100);
    let entries = compare(&l, &r, options(), &AtomicBool::new(false)).unwrap();
    let mut items = plan_sync(&entries, SyncDirection::Both, false);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, Status::RightNewer);
    // The user deliberately chooses to push the older left copy over.
    items[0].action = Some(SyncAction::CopyToRight);

    for (spec, policy) in sync_jobs(&items, &l, &r) {
        run_ok(spec, policy);
    }

    assert_eq!(fs::read(r.join("doc.txt")).unwrap(), b"old left");
}
