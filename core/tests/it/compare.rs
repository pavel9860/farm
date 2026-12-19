//! Folder compare in each mode, and synchronisation plans and jobs.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain

use farm_core::compare::sync::{SyncAction, SyncDirection, SyncItem, plan_sync, sync_jobs};
use farm_core::compare::{CompareEntry, CompareMode, CompareOptions, Status, compare};
use farm_core::jobs::{ConflictPolicy, JobSpec};
use filetime::{FileTime, set_file_mtime};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

const T0: i64 = 1_700_000_000;

fn file(dir: &Path, name: &str, content: &[u8], mtime: i64) {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, content).unwrap();
    set_file_mtime(&path, FileTime::from_unix_time(mtime, 0)).unwrap();
}

fn run(l: &Path, r: &Path, mode: CompareMode, recursive: bool) -> Vec<(String, Status)> {
    let cancel = AtomicBool::new(false);
    compare(l, r, CompareOptions { mode, recursive }, &cancel)
        .unwrap()
        .into_iter()
        .map(|e| (e.rel.to_string_lossy().into_owned(), e.status))
        .collect()
}

fn status_of(result: &[(String, Status)], name: &str) -> Status {
    result
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("{name} missing from {result:?}"))
        .1
}

struct Pair {
    _tmp: TempDir,
    l: PathBuf,
    r: PathBuf,
}

fn pair() -> Pair {
    let tmp = TempDir::new().unwrap();
    let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
    fs::create_dir(&l).unwrap();
    fs::create_dir(&r).unwrap();
    Pair { _tmp: tmp, l, r }
}

#[test]
fn size_and_time_mode() {
    let p = pair();
    file(&p.l, "same", b"abc", T0);
    file(&p.r, "same", b"abc", T0);
    file(&p.l, "fat", b"abc", T0 + 1);
    file(&p.r, "fat", b"abc", T0);
    file(&p.l, "newer-left", b"abcd", T0 + 10);
    file(&p.r, "newer-left", b"abc", T0);
    file(&p.l, "newer-right", b"abc", T0);
    file(&p.r, "newer-right", b"abc", T0 + 3);
    file(&p.l, "size-only", b"abcd", T0);
    file(&p.r, "size-only", b"abc", T0);
    file(&p.l, "left-only", b"x", T0);
    file(&p.r, "right-only", b"x", T0);
    fs::create_dir(p.l.join("dir")).unwrap();
    fs::create_dir(p.r.join("dir")).unwrap();
    fs::create_dir(p.l.join("kind")).unwrap();
    file(&p.r, "kind", b"x", T0);
    let res = run(&p.l, &p.r, CompareMode::SizeTime, false);
    assert_eq!(status_of(&res, "same"), Status::Same);
    assert_eq!(
        status_of(&res, "fat"),
        Status::Same,
        "within the 2 s FAT tolerance"
    );
    assert_eq!(status_of(&res, "newer-left"), Status::LeftNewer);
    assert_eq!(status_of(&res, "newer-right"), Status::RightNewer);
    assert_eq!(status_of(&res, "size-only"), Status::Different);
    assert_eq!(status_of(&res, "left-only"), Status::LeftOnly);
    assert_eq!(status_of(&res, "right-only"), Status::RightOnly);
    assert_eq!(status_of(&res, "dir"), Status::Same);
    assert_eq!(status_of(&res, "kind"), Status::Different);
    let names: Vec<_> = res.iter().map(|(n, _)| n.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "results are sorted by name");
}

#[test]
fn size_mode_ignores_times() {
    let p = pair();
    file(&p.l, "a", b"abc", T0 + 100);
    file(&p.r, "a", b"xyz", T0);
    file(&p.l, "b", b"abcd", T0);
    file(&p.r, "b", b"abc", T0);
    let res = run(&p.l, &p.r, CompareMode::Size, false);
    assert_eq!(status_of(&res, "a"), Status::Same);
    assert_eq!(status_of(&res, "b"), Status::Different);
}

#[test]
fn content_mode_reads_the_bytes() {
    let p = pair();
    file(&p.l, "equal", b"same bytes", T0 + 100);
    file(&p.r, "equal", b"same bytes", T0);
    file(&p.l, "flipped", b"same bytes", T0);
    file(&p.r, "flipped", b"same bytez", T0);
    file(&p.l, "flipped-newer", b"same bytes", T0 + 100);
    file(&p.r, "flipped-newer", b"same bytez", T0);
    // Equal size, difference past the first 1 MiB chunk.
    let mut big = vec![7u8; (1 << 20) + 10];
    file(&p.l, "big", &big, T0);
    big[(1 << 20) + 5] = 8;
    file(&p.r, "big", &big, T0);
    let res = run(&p.l, &p.r, CompareMode::Content, false);
    assert_eq!(
        status_of(&res, "equal"),
        Status::Same,
        "times do not matter"
    );
    assert_eq!(status_of(&res, "flipped"), Status::Different);
    assert_eq!(status_of(&res, "flipped-newer"), Status::LeftNewer);
    assert_eq!(status_of(&res, "big"), Status::Different);
}

#[test]
fn recursive_descends_into_common_directories_only() {
    let p = pair();
    file(&p.l, "sub/inner", b"a", T0 + 50);
    file(&p.r, "sub/inner", b"a", T0);
    file(&p.l, "sub/deep/x", b"a", T0);
    file(&p.l, "lonely/y", b"a", T0);
    let flat = run(&p.l, &p.r, CompareMode::SizeTime, false);
    assert_eq!(flat.len(), 2);
    let res = run(&p.l, &p.r, CompareMode::SizeTime, true);
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(status_of(&res, "lonely"), Status::LeftOnly);
    assert!(
        !res.iter()
            .any(|(n, _)| n.starts_with(&format!("lonely{sep}")))
    );
    assert_eq!(
        status_of(&res, &format!("sub{sep}inner")),
        Status::LeftNewer
    );
    assert_eq!(status_of(&res, &format!("sub{sep}deep")), Status::LeftOnly);
}

#[test]
fn cancel_stops_the_comparison() {
    let p = pair();
    file(&p.l, "a", b"a", T0);
    file(&p.r, "a", b"a", T0);
    let cancel = AtomicBool::new(true);
    let err = compare(&p.l, &p.r, CompareOptions::default(), &cancel).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
}

#[cfg(unix)]
#[test]
fn symlinks_are_compared_by_target_and_not_followed() {
    let p = pair();
    std::os::unix::fs::symlink("t1", p.l.join("link")).unwrap();
    std::os::unix::fs::symlink("t1", p.r.join("link")).unwrap();
    std::os::unix::fs::symlink("t1", p.l.join("other")).unwrap();
    std::os::unix::fs::symlink("t2", p.r.join("other")).unwrap();
    fs::create_dir(p.l.join("real")).unwrap();
    file(&p.l, "real/f", b"x", T0);
    std::os::unix::fs::symlink(p.l.join("real"), p.r.join("real")).unwrap();
    let res = run(&p.l, &p.r, CompareMode::Content, true);
    assert_eq!(status_of(&res, "link"), Status::Same);
    assert_eq!(status_of(&res, "other"), Status::Different);
    assert_eq!(status_of(&res, "real"), Status::Different);
    assert!(!res.iter().any(|(n, _)| n.contains('f') && n != "real"));
}

fn entry(rel: &str, status: Status) -> CompareEntry {
    CompareEntry {
        rel: rel.into(),
        status,
        is_dir: false,
    }
}

fn actions(items: &[SyncItem]) -> Vec<(String, Option<SyncAction>)> {
    items
        .iter()
        .map(|i| (i.rel.to_string_lossy().into_owned(), i.action))
        .collect()
}

#[test]
fn sync_plans_follow_the_direction() {
    use SyncAction::*;
    let entries = [
        entry("lo", Status::LeftOnly),
        entry("ro", Status::RightOnly),
        entry("ln", Status::LeftNewer),
        entry("rn", Status::RightNewer),
        entry("df", Status::Different),
        entry("eq", Status::Same),
    ];
    let both = plan_sync(&entries, SyncDirection::Both, false);
    let s = |n: &str| n.to_string();
    assert_eq!(
        actions(&both),
        [
            (s("lo"), Some(CopyToRight)),
            (s("ro"), Some(CopyToLeft)),
            (s("ln"), Some(CopyToRight)),
            (s("rn"), Some(CopyToLeft)),
            (s("df"), None),
        ]
    );
    let both_trash = plan_sync(&entries, SyncDirection::Both, true);
    assert_eq!(
        actions(&both_trash),
        actions(&both),
        "nothing is an orphan both ways"
    );
    let mirror = plan_sync(&entries, SyncDirection::LeftToRight, false);
    assert_eq!(mirror[1].action, None);
    assert_eq!(mirror[3].action, None);
    let mirror = plan_sync(&entries, SyncDirection::LeftToRight, true);
    assert_eq!(mirror[1].action, Some(TrashRight));
    let back = plan_sync(&entries, SyncDirection::RightToLeft, true);
    assert_eq!(back[0].action, Some(TrashLeft));
    assert_eq!(back[2].action, None);
    let mut item = both[4].clone();
    item.cycle();
    assert_eq!(item.action, Some(CopyToRight));
    item.cycle();
    assert_eq!(item.action, Some(CopyToLeft));
    item.cycle();
    assert_eq!(item.action, None);
}

#[test]
fn sync_jobs_group_by_direction_and_destination() {
    use SyncAction::*;
    let l = Path::new("/l");
    let r = Path::new("/r");
    let sep = std::path::MAIN_SEPARATOR;
    let mut items = plan_sync(
        &[
            entry("a", Status::LeftOnly),
            entry("b", Status::LeftNewer),
            entry("c", Status::RightOnly),
            entry("sub/d", Status::LeftNewer),
            entry("e", Status::Different),
            entry("f", Status::RightOnly),
            entry("g", Status::LeftOnly),
        ],
        SyncDirection::Both,
        false,
    );
    items[4].action = Some(CopyToRight);
    items[5].action = Some(TrashRight);
    items[6].action = None;
    let jobs = sync_jobs(&items, l, r);
    let copy = |sources: &[&str], dest: String, policy| {
        (
            JobSpec::Copy {
                sources: sources.iter().map(PathBuf::from).collect(),
                dest: PathBuf::from(dest),
            },
            policy,
        )
    };
    assert_eq!(
        jobs,
        [
            copy(
                &["/l/sub/d"],
                format!("/r/sub{sep}"),
                ConflictPolicy::OverwriteIfNewer
            ),
            copy(&["/l/e"], format!("/r{sep}"), ConflictPolicy::Overwrite),
            copy(
                &["/l/b"],
                format!("/r{sep}"),
                ConflictPolicy::OverwriteIfNewer
            ),
            // Entries found on one side only replace nothing that
            // appears at the destination after the comparison.
            copy(&["/l/a"], format!("/r{sep}"), ConflictPolicy::Skip),
            copy(&["/r/c"], format!("/l{sep}"), ConflictPolicy::Skip),
            (
                JobSpec::Trash {
                    paths: vec![PathBuf::from("/r/f")]
                },
                ConflictPolicy::Ask
            ),
        ]
    );
}
