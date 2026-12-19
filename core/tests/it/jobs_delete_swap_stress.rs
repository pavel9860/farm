//! Heavier symlink-swap races against the openat-based delete: swaps at
//! every level (the item itself, a child, a grandchild), with names that
//! hold newlines and invalid UTF-8. The default run is short; run
//! `cargo test --release --test it jobs_delete_swap_stress -- --ignored` for
//! thousands of rounds.
#![cfg(unix)]

use crate::jobs_common::{TIMEOUT, write};
use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobEvent, JobManager, JobSpec};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

fn odd_name() -> &'static OsStr {
    OsStr::from_bytes(b"odd\nname\xff")
}

fn build_tree(root: &Path) {
    let odd = root.join(odd_name());
    for i in 0..8 {
        write(&odd.join(format!("f{i}")), b"inside");
        write(&odd.join(format!("nested/g{i}")), b"inside");
        write(&root.join(format!("h{i}")), b"inside");
    }
}

/// Replaces each of `targets` with a link to `outside` and back, in turn.
fn swapper(targets: Vec<PathBuf>, outside: PathBuf, stop: Arc<AtomicBool>) {
    let mut i = 0;
    while !stop.load(Ordering::Relaxed) {
        let target = &targets[i % targets.len()];
        i += 1;
        let mut parked = target.as_os_str().to_owned();
        parked.push(".parked");
        if fs::rename(target, &parked).is_ok() {
            let _ = symlink(&outside, target);
            thread::yield_now();
            let _ = fs::remove_file(target);
            let _ = fs::rename(&parked, target);
        }
        thread::yield_now();
    }
}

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
                m.answer_error(id, ErrorAnswer::SkipAll)
            }
            JobEvent::Finished { id: fid, .. } if fid == id => return,
            JobEvent::Progress { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
}

fn outside_intact(outside: &Path) -> bool {
    (0..8).all(|i| {
        fs::read(outside.join(format!("f{i}"))).is_ok_and(|c| c == b"keep")
            && fs::read(outside.join(format!("nested/g{i}"))).is_ok_and(|c| c == b"keep")
    })
}

fn race(max_rounds: usize, budget: Duration) {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    for i in 0..8 {
        write(&outside.join(format!("f{i}")), b"keep");
        write(&outside.join(format!("nested/g{i}")), b"keep");
    }
    let started = Instant::now();
    let mut rounds = 0;
    while rounds < max_rounds && started.elapsed() < budget {
        rounds += 1;
        let root = tmp.path().join(format!("victim{rounds}"));
        build_tree(&root);
        let odd = root.join(odd_name());
        let targets = vec![root.clone(), odd.clone(), odd.join("nested")];
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (outside, stop) = (outside.clone(), Arc::clone(&stop));
            thread::spawn(move || swapper(targets, outside, stop))
        };
        delete_answering_errors(&root);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
        assert!(outside_intact(&outside), "round {rounds}: escaped the tree");
        let _ = fs::remove_dir_all(&root);
        for p in [&root, &odd, &odd.join("nested")] {
            let mut parked = p.as_os_str().to_owned();
            parked.push(".parked");
            let _ = fs::remove_file(&parked);
            let _ = fs::remove_dir_all(&parked);
        }
    }
    assert!(rounds >= 10, "only {rounds} rounds ran");
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn swaps_at_every_level_never_escape_the_tree() {
    race(100, Duration::from_secs(5));
}

#[test]
#[ignore = "stress: run with --release -- --ignored"]
fn swaps_at_every_level_never_escape_the_tree_stress() {
    race(5000, Duration::from_secs(120));
}
