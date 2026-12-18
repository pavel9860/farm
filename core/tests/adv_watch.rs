//! DirWatcher with two panels showing the same directory under different
//! spellings (a symlink and its target): both must be told about every
//! change, also after one of them stops watching.

#![cfg(unix)]

use farm_core::watch::DirWatcher;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Drains for `timeout` and returns every directory reported.
fn reports(w: &DirWatcher, timeout: Duration) -> Vec<PathBuf> {
    let deadline = Instant::now() + timeout;
    let mut all = Vec::new();
    while Instant::now() < deadline {
        all.extend(w.drain());
        sleep(Duration::from_millis(20));
    }
    all.sort();
    all.dedup();
    all
}

fn settle(w: &DirWatcher) {
    sleep(Duration::from_millis(200));
    w.drain();
}

fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    (tmp, real, link)
}

fn check_both_reported(real: &Path, link: &Path, order: [&Path; 2]) {
    let mut w = DirWatcher::new();
    w.set_dirs(&[order[0].to_path_buf(), order[1].to_path_buf()]);
    settle(&w);
    fs::write(real.join("new.txt"), b"x").unwrap();
    let got = reports(&w, Duration::from_millis(800));
    assert!(
        got.iter().any(|d| d == real),
        "target not reported: {got:?}"
    );
    assert!(
        got.iter().any(|d| d == link),
        "symlink not reported: {got:?}"
    );
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "FSEvents reports only one spelling of a linked directory; see PLAN.md known gaps"
)]
fn symlink_and_target_are_both_reported_link_first() {
    let (_tmp, real, link) = setup();
    check_both_reported(&real, &link, [&link, &real]);
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "FSEvents reports only one spelling of a linked directory; see PLAN.md known gaps"
)]
fn symlink_and_target_are_both_reported_target_first() {
    let (_tmp, real, link) = setup();
    check_both_reported(&real, &link, [&real, &link]);
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "FSEvents reports only one spelling of a linked directory; see PLAN.md known gaps"
)]
fn unwatching_one_spelling_keeps_the_other_alive() {
    for keep_link in [false, true] {
        let (_tmp, real, link) = setup();
        let mut w = DirWatcher::new();
        w.set_dirs(&[real.clone(), link.clone()]);
        let kept = if keep_link {
            link.clone()
        } else {
            real.clone()
        };
        w.set_dirs(std::slice::from_ref(&kept));
        settle(&w);
        fs::write(real.join("after.txt"), b"x").unwrap();
        let got = reports(&w, Duration::from_millis(800));
        assert!(
            got.contains(&kept),
            "keep_link={keep_link}: {kept:?} no longer reported ({got:?}, backend {:?})",
            w.backend_for(&kept)
        );
        assert!(w.backend_for(&kept).is_some());
    }
}
