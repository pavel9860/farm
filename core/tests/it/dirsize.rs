//! Recursive folder sizes on a worker thread: totals, symbolic links and
//! hard links, the mtime-checked cache, invalidation and cancel.

use farm_core::dirsize::{DirSize, DirSizer};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

fn write(path: &Path, len: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
}

fn mtime(dir: &Path) -> Option<SystemTime> {
    fs::symlink_metadata(dir).unwrap().modified().ok()
}

/// Polls until `dir` is no longer pending and returns its results.
fn wait(sizer: &mut DirSizer, dir: &Path) -> Vec<(PathBuf, io::Result<DirSize>)> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut all = Vec::new();
    loop {
        all.extend(sizer.poll());
        if !sizer.is_pending(dir) {
            return all;
        }
        assert!(Instant::now() < deadline, "size of {dir:?} never arrived");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn totals_cover_the_whole_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    write(&root.join("a"), 10);
    write(&root.join("sub/b"), 20);
    write(&root.join("sub/deeper/c"), 30);
    fs::create_dir(root.join("empty")).unwrap();

    let mut sizer = DirSizer::new();
    sizer.request(&root);
    assert!(sizer.is_busy());
    let results = wait(&mut sizer, &root);

    let expected = DirSize {
        bytes: 60,
        files: 3,
        dirs: 3,
        unreadable: 0,
    };
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, root);
    assert_eq!(results[0].1.as_ref().unwrap(), &expected);
    assert_eq!(sizer.get(&root, mtime(&root)), Some(expected));
    assert!(!sizer.is_busy());
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_and_hard_links_count_once() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    write(&outside.join("huge"), 5000);
    let root = tmp.path().join("root");
    write(&root.join("file"), 100);
    fs::hard_link(root.join("file"), root.join("again")).unwrap();
    symlink(&outside, root.join("dirlink")).unwrap();
    symlink(outside.join("huge"), root.join("filelink")).unwrap();

    let mut sizer = DirSizer::new();
    sizer.request(&root);
    wait(&mut sizer, &root);
    let size = sizer.get(&root, mtime(&root)).unwrap();

    assert_eq!(size.bytes, 100, "{size:?}");
    assert_eq!(size.files, 3, "one hard-linked file plus two links");
    assert_eq!(size.dirs, 0);
}

#[test]
fn cache_is_checked_against_mtime_and_invalidated_upwards() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    write(&root.join("sub/a"), 1);
    let sub = root.join("sub");
    let mut sizer = DirSizer::new();
    sizer.request(&root);
    sizer.request(&sub);
    wait(&mut sizer, &root);
    wait(&mut sizer, &sub);
    let (root_time, sub_time) = (mtime(&root), mtime(&sub));
    assert!(sizer.get(&root, root_time).is_some());

    let other_time = root_time.map(|t| t + Duration::from_secs(1));
    assert_eq!(sizer.get(&root, other_time), None, "stale by mtime");

    sizer.invalidate(&sub);
    assert_eq!(sizer.get(&sub, sub_time), None);
    assert_eq!(sizer.get(&root, root_time), None, "ancestors drop too");

    sizer.request(&sub);
    wait(&mut sizer, &sub);
    sizer.invalidate(&root);
    assert!(sizer.get(&sub, sub_time).is_some(), "descendants stay");
}

#[test]
fn errors_are_reported_and_not_cached() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("plain");
    write(&file, 3);
    let missing = tmp.path().join("missing");
    let mut sizer = DirSizer::new();
    sizer.request(&file);
    sizer.request(&missing);
    let mut results = wait(&mut sizer, &file);
    results.extend(wait(&mut sizer, &missing));

    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|(_, r)| r.is_err()));
    assert_eq!(sizer.get(&file, mtime(&file)), None);
}

#[test]
fn cancel_drops_queued_work_and_late_results() {
    let tmp = tempfile::tempdir().unwrap();
    let wide = tmp.path().join("wide");
    for d in 0..40 {
        for f in 0..50 {
            write(&wide.join(format!("d{d}/f{f}")), 1);
        }
    }
    let small = tmp.path().join("small");
    write(&small.join("x"), 1);

    let mut sizer = DirSizer::new();
    sizer.request(&wide);
    sizer.request(&small);
    sizer.cancel();
    assert!(!sizer.is_busy());
    std::thread::sleep(Duration::from_millis(200));
    assert!(sizer.poll().is_empty(), "cancelled walks report nothing");
    assert_eq!(sizer.get(&small, mtime(&small)), None);

    sizer.request(&small);
    wait(&mut sizer, &small);
    assert_eq!(sizer.get(&small, mtime(&small)).unwrap().files, 1);
}
