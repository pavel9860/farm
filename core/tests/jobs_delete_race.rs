//! A directory swapped for a symbolic link while a delete runs must never
//! make the delete reach the link's target (CVE-2022-21658 class).
#![cfg(unix)]

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobEvent, JobManager, JobSpec};
use jobs_common::{TIMEOUT, write};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const OUTSIDE_FILES: usize = 40;

fn build_tree(root: &Path) {
    for i in 0..30 {
        write(&root.join(format!("sub/f{i}")), b"inside");
        write(&root.join(format!("sub/nested/g{i}")), b"inside");
    }
    for i in 0..10 {
        write(&root.join(format!("h{i}")), b"inside");
    }
}

/// Repeatedly replaces `root/sub` with a link to `outside` and back.
fn swapper(root: PathBuf, outside: PathBuf, stop: Arc<AtomicBool>) {
    let sub = root.join("sub");
    let parked = root.join("parked");
    while !stop.load(Ordering::Relaxed) {
        if fs::rename(&sub, &parked).is_ok() {
            let _ = symlink(&outside, &sub);
            thread::yield_now();
            let _ = fs::remove_file(&sub);
            let _ = fs::rename(&parked, &sub);
        }
        thread::yield_now();
    }
}

/// Runs the delete, skipping every error the races cause.
fn delete_answering_errors(root: &Path) {
    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Delete {
            paths: vec![root.to_path_buf()],
        },
        ConflictPolicy::Ask,
    );
    loop {
        match m.wait_event(TIMEOUT).expect("delete job stalled") {
            JobEvent::Error { id: eid, .. } if eid == id => {
                m.answer_error(id, ErrorAnswer::SkipAll);
            }
            JobEvent::Finished { id: fid, .. } if fid == id => return,
            JobEvent::Progress { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
}

fn outside_intact(outside: &Path) -> bool {
    (0..OUTSIDE_FILES)
        .all(|i| fs::read(outside.join(format!("keep{i}"))).is_ok_and(|c| c == b"keep"))
        && fs::read(outside.join("deeper/keep")).is_ok_and(|c| c == b"keep")
}

#[test]
fn swapping_a_directory_for_a_symlink_never_escapes_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    for i in 0..OUTSIDE_FILES {
        write(&outside.join(format!("keep{i}")), b"keep");
    }
    write(&outside.join("deeper/keep"), b"keep");
    let started = Instant::now();
    let mut rounds = 0;
    while rounds < 300 && started.elapsed() < Duration::from_secs(8) {
        rounds += 1;
        let root = tmp.path().join(format!("victim{rounds}"));
        build_tree(&root);
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (root, outside, stop) = (root.clone(), outside.clone(), Arc::clone(&stop));
            thread::spawn(move || swapper(root, outside, stop))
        };
        delete_answering_errors(&root);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
        assert!(
            outside_intact(&outside),
            "round {rounds}: the delete removed files outside the tree"
        );
        // Whatever the races left behind is removed without the swapper.
        let _ = fs::remove_file(root.join("sub"));
        delete_answering_errors(&root);
        assert!(!root.exists(), "round {rounds}: leftovers in {root:?}");
    }
    assert!(rounds >= 20, "only {rounds} rounds ran");
}
