//! REV-002: live notification of external changes to the panel directories.

use farm_core::watch::{DirWatcher, POLL_INTERVAL, WatchBackend};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

const QUICK: Duration = Duration::from_secs(1);

/// Drains until `dir` is reported or `timeout` passes.
fn reported_within(w: &DirWatcher, dir: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if w.drain().iter().any(|d| d == dir) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(20));
    }
}

/// Lets trailing events of the previous step arrive, then discards them.
fn settle(w: &DirWatcher) {
    sleep(Duration::from_millis(150));
    w.drain();
}

fn watched(dir: &Path) -> DirWatcher {
    let mut w = DirWatcher::new();
    w.set_dirs(&[dir.to_path_buf()]);
    w
}

#[test]
fn native_backend_is_used_where_available() {
    let tmp = tempfile::tempdir().unwrap();
    let w = watched(tmp.path());
    if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        assert_eq!(w.backend(), WatchBackend::Native);
        assert_eq!(w.backend_for(tmp.path()), Some(WatchBackend::Native));
    }
}

#[test]
fn create_modify_delete_and_rename_are_reported_within_a_second() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let w = watched(&dir);
    let file = dir.join("a.txt");

    fs::write(&file, "1").unwrap();
    assert!(reported_within(&w, &dir, QUICK), "create");
    settle(&w);

    fs::write(&file, "22").unwrap();
    assert!(reported_within(&w, &dir, QUICK), "modify");
    settle(&w);

    fs::rename(&file, dir.join("b.txt")).unwrap();
    assert!(reported_within(&w, &dir, QUICK), "rename");
    settle(&w);

    fs::remove_file(dir.join("b.txt")).unwrap();
    assert!(reported_within(&w, &dir, QUICK), "delete");
}

#[test]
fn reading_a_file_is_not_a_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    fs::write(dir.join("r.txt"), "data").unwrap();
    let w = watched(&dir);
    settle(&w);
    fs::read(dir.join("r.txt")).unwrap();
    fs::read_dir(&dir).unwrap().for_each(drop);
    sleep(Duration::from_millis(300));
    assert!(w.drain().is_empty());
}

#[test]
fn unwatched_sibling_changes_are_not_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let w = watched(&a);
    // FSEvents may still deliver the creation of the folders above.
    sleep(Duration::from_millis(400));
    w.drain();
    fs::write(b.join("x"), "x").unwrap();
    fs::create_dir(b.join("sub")).unwrap();
    sleep(Duration::from_millis(400));
    assert!(w.drain().is_empty());
}

#[test]
fn set_dirs_moves_watches_to_the_new_set() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let mut w = watched(&a);
    w.set_dirs(std::slice::from_ref(&b));
    assert_eq!(w.backend_for(&a), None);
    assert!(w.backend_for(&b).is_some());
    fs::write(a.join("x"), "x").unwrap();
    fs::write(b.join("y"), "y").unwrap();
    assert!(reported_within(&w, &b, QUICK));
    sleep(Duration::from_millis(200));
    assert!(!w.drain().contains(&a));

    w.set_dirs(&[]);
    fs::write(b.join("z"), "z").unwrap();
    sleep(Duration::from_millis(300));
    assert!(w.drain().is_empty());
}

#[test]
fn a_burst_of_events_drains_as_one_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let mut w = DirWatcher::new();
    w.set_dirs(&[a.clone(), b.clone()]);
    sleep(Duration::from_millis(400));
    w.drain();
    for i in 0..1000 {
        fs::write(a.join(format!("f{i}")), "").unwrap();
    }
    sleep(Duration::from_millis(500));
    assert_eq!(w.drain(), vec![a]);
    assert!(w.drain().is_empty());
}

#[test]
fn debounce_holds_back_and_then_delivers_the_last_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let mut w = watched(&dir);
    let interval = Duration::from_secs(1);
    let t0 = Instant::now();

    fs::write(dir.join("1"), "").unwrap();
    sleep(Duration::from_millis(300));
    assert_eq!(w.drain_debounced(t0, interval), vec![dir.clone()]);

    fs::write(dir.join("2"), "").unwrap();
    sleep(Duration::from_millis(300));
    assert!(
        w.drain_debounced(t0 + Duration::from_millis(100), interval)
            .is_empty()
    );
    assert_eq!(w.next_due(interval), Some(t0 + interval));
    assert!(
        w.drain_debounced(t0 + Duration::from_millis(900), interval)
            .is_empty()
    );
    assert_eq!(
        w.drain_debounced(t0 + interval, interval),
        vec![dir.clone()]
    );
    assert_eq!(w.next_due(interval), None);
    assert!(w.drain_debounced(t0 + 3 * interval, interval).is_empty());
}

#[test]
fn deleting_or_renaming_the_watched_directory_is_reported_and_rewatchable() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cwd");
    fs::create_dir(&dir).unwrap();
    let mut w = watched(&dir);
    fs::remove_dir(&dir).unwrap();
    assert!(
        reported_within(&w, &dir, QUICK),
        "delete of the watched dir"
    );

    fs::create_dir(&dir).unwrap();
    w.set_dirs(std::slice::from_ref(&dir));
    settle(&w);
    fs::write(dir.join("new"), "").unwrap();
    assert!(
        reported_within(&w, &dir, QUICK),
        "recreated dir is watched again"
    );
    settle(&w);

    fs::rename(&dir, tmp.path().join("moved")).unwrap();
    // ReadDirectoryChangesW reports only a watched folder's children, so a
    // rename of the folder itself is silent on Windows (see PLAN.md).
    if !cfg!(windows) {
        assert!(
            reported_within(&w, &dir, QUICK),
            "rename of the watched dir"
        );
    }
}

#[test]
fn missing_directory_is_retried_by_the_next_set_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir: PathBuf = tmp.path().join("later");
    let mut w = DirWatcher::new();
    w.set_dirs(std::slice::from_ref(&dir));
    assert_eq!(w.backend_for(&dir), None);
    fs::create_dir(&dir).unwrap();
    w.set_dirs(std::slice::from_ref(&dir));
    assert!(w.backend_for(&dir).is_some());
}

#[test]
fn poll_backend_reports_changes() {
    // Generous waits: a loaded machine may delay a scan by several
    // intervals; the test only checks what is reported, not how fast.
    let patience = 25 * POLL_INTERVAL;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let mut w = DirWatcher::with_backend(WatchBackend::Poll);
    assert_eq!(w.backend(), WatchBackend::Poll);
    w.set_dirs(std::slice::from_ref(&dir));
    assert_eq!(w.backend_for(&dir), Some(WatchBackend::Poll));
    fs::write(dir.join("p.txt"), "x").unwrap();
    assert!(
        reported_within(&w, &dir, patience),
        "create seen by a poll scan"
    );

    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("q"), "q").unwrap();
    sleep(2 * POLL_INTERVAL);
    // A late second report of `dir` (e.g. its mtime settling) is fine;
    // the unwatched directory must never be reported.
    assert!(
        !w.drain().iter().any(|d| d == other.path()),
        "unwatched dir stays quiet"
    );

    fs::remove_file(dir.join("p.txt")).unwrap();
    assert!(
        reported_within(&w, &dir, patience),
        "delete seen by a poll scan"
    );
}
