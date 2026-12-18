//! OPS-002 copy jobs: destination rules, tree copy, metadata, conflicts,
//! refusals, errors, cancellation and large inputs.

mod jobs_common;

use farm_core::jobs::{
    ConflictAnswer, ConflictPolicy, ConflictResolution, ErrorAnswer, JobEvent, JobManager, Phase,
    describe,
};
use jobs_common::*;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn copies_file_into_existing_directory_with_mtime() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a.txt");
    let dest = tmp.path().join("out");
    write(&src, b"hello");
    age(&src, 3600);
    fs::create_dir(&dest).unwrap();

    let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hello");
    assert_eq!(mtime(&dest.join("a.txt")), mtime(&src));
    assert_eq!((report.files_done, report.bytes_done), (1, 5));
    assert!(report.errors.is_empty() && !report.cancelled);
    assert_eq!(names(&dest), ["a.txt"]);
}

#[cfg(unix)]
#[test]
fn preserves_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("script");
    write(&src, b"#!/bin/sh\n");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o751)).unwrap();
    let dir = tmp.path().join("d");
    write(&dir.join("f"), b"");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o705)).unwrap();
    let dest = tmp.path().join("out");

    run_ok(copy(&[&src, &dir], &dest), ConflictPolicy::Ask);

    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&dest.join("script")), 0o751);
    assert_eq!(mode(&dest.join("d")), 0o705);
}

#[test]
fn single_source_to_missing_dest_is_copied_as_dest() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a.txt");
    write(&src, b"x");
    let dest = tmp.path().join("new/b.txt");

    run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(fs::read(&dest).unwrap(), b"x");
    assert_eq!(names(&tmp.path().join("new")), ["b.txt"]);
}

#[test]
fn single_directory_to_missing_dest_is_copied_as_dest() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("f"), b"x");
    let dest = tmp.path().join("e");

    run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(fs::read(dest.join("f")).unwrap(), b"x");
}

#[test]
fn several_sources_create_missing_dest_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    write(&a, b"1");
    write(&b, b"2");
    let dest = tmp.path().join("out");

    run_ok(copy(&[&a, &b], &dest), ConflictPolicy::Ask);

    assert_eq!(names(&dest), ["a", "b"]);
}

#[test]
fn trailing_separator_means_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    write(&a, b"1");
    let mut dest = tmp.path().join("out").into_os_string();
    dest.push(std::path::MAIN_SEPARATOR_STR);

    run_ok(copy(&[&a], Path::new(&dest)), ConflictPolicy::Ask);

    assert_eq!(names(&tmp.path().join("out")), ["a"]);
}

#[test]
fn copies_tree_with_empty_files_and_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("tree");
    write(&src.join("top.txt"), b"top");
    write(&src.join("sub/empty"), b"");
    write(&src.join("sub/deeper/leaf.bin"), &[7u8; 3000]);
    fs::create_dir(src.join("emptydir")).unwrap();
    let dest = tmp.path().join("out");
    fs::create_dir(&dest).unwrap();

    let (report, events) = run(copy(&[&src], &dest), ConflictPolicy::Ask);

    let out = dest.join("tree");
    assert_eq!(fs::read(out.join("top.txt")).unwrap(), b"top");
    assert_eq!(fs::read(out.join("sub/empty")).unwrap(), b"");
    assert_eq!(
        fs::read(out.join("sub/deeper/leaf.bin")).unwrap(),
        vec![7u8; 3000]
    );
    assert!(out.join("emptydir").is_dir());
    assert_eq!((report.files_done, report.bytes_done), (3, 3003));

    let progress = progresses(&events);
    let first_running = progress
        .iter()
        .position(|p| p.phase == Phase::Running)
        .unwrap();
    assert!(
        progress[..first_running]
            .iter()
            .all(|p| p.phase == Phase::Scanning)
    );
    assert_eq!(
        (
            progress[first_running].files_total,
            progress[first_running].bytes_total
        ),
        (3, 3003)
    );
    let last = progress.last().unwrap();
    assert_eq!((last.files_done, last.bytes_done), (3, 3003));
    assert!(matches!(events.last(), Some(JobEvent::Finished { .. })));
}

#[test]
fn merges_into_existing_directory_with_per_file_conflicts() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("new.txt"), b"new");
    write(&src.join("same.txt"), b"from source");
    write(&src.join("sub/inner.txt"), b"inner");
    let dest = tmp.path().join("out");
    write(&dest.join("d/same.txt"), b"kept");
    write(&dest.join("d/only_in_dest.txt"), b"untouched");
    write(&dest.join("d/sub/other.txt"), b"other");

    let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Skip);

    let out = dest.join("d");
    assert_eq!(
        names(&out),
        ["new.txt", "only_in_dest.txt", "same.txt", "sub"]
    );
    assert_eq!(fs::read(out.join("same.txt")).unwrap(), b"kept");
    assert_eq!(names(&out.join("sub")), ["inner.txt", "other.txt"]);
    assert_eq!((report.files_done, report.skipped), (2, 1));
}

#[test]
fn refuses_copying_directory_into_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("sub/f"), b"x");

    for dest in [src.join("sub"), src.clone(), tmp.path().to_path_buf()] {
        let (report, events) = run(copy(&[&src], &dest), ConflictPolicy::Overwrite);
        assert_eq!(report.errors.len(), 1, "dest {dest:?}");
        assert!(report.errors[0].1.contains("into itself"));
        assert_eq!(report.files_done, 0);
        assert!(
            progresses(&events)
                .iter()
                .all(|p| p.phase == Phase::Scanning)
        );
    }
    assert_eq!(names(&src), ["sub"]);
    assert_eq!(names(&src.join("sub")), ["f"]);
}

#[test]
fn refuses_copying_file_onto_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a.txt");
    write(&src, b"data");

    for dest in [tmp.path().to_path_buf(), src.clone()] {
        let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Overwrite);
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].1.contains("onto itself"));
    }
    assert_eq!(fs::read(&src).unwrap(), b"data");
    assert_eq!(names(tmp.path()), ["a.txt"]);
}

#[test]
fn ask_conflict_round_trip_with_apply_to_all() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let dest = tmp.path().join("dest");
    for name in ["a", "b", "c"] {
        write(&src.join(name), b"new content");
        write(&dest.join(name), b"old");
    }
    age(&dest.join("a"), 7200);
    let sources: Vec<_> = ["a", "b", "c"].iter().map(|n| src.join(n)).collect();
    let refs: Vec<&Path> = sources.iter().map(|p| p.as_path()).collect();

    let mut m = JobManager::new();
    let id = m.submit(copy(&refs, &dest), ConflictPolicy::Ask);
    match next_notable(&m, id) {
        JobEvent::Conflict {
            src: s,
            dest: d,
            src_size,
            dest_size,
            src_modified,
            dest_modified,
            ..
        } => {
            assert_eq!((s, d), (src.join("a"), dest.join("a")));
            assert_eq!((src_size, dest_size), (11, 3));
            assert!(src_modified.unwrap() > dest_modified.unwrap());
        }
        other => panic!("expected Conflict, got {other:?}"),
    }
    m.answer_conflict(
        id,
        ConflictResolution {
            answer: ConflictAnswer::Overwrite,
            apply_to_all: true,
        },
    );
    let report = finish(&m, id);

    for name in ["a", "b", "c"] {
        assert_eq!(fs::read(dest.join(name)).unwrap(), b"new content");
    }
    assert_eq!((report.files_done, report.skipped), (3, 0));
    assert!(!has_temp_files(&dest));
}

#[test]
fn ask_conflict_without_apply_to_all_asks_each_time() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let dest = tmp.path().join("dest");
    for name in ["a", "b"] {
        write(&src.join(name), b"new");
        write(&dest.join(name), b"old");
    }
    let (a, b) = (src.join("a"), src.join("b"));

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&a, &b], &dest), ConflictPolicy::Ask);
    for answer in [ConflictAnswer::Skip, ConflictAnswer::Overwrite] {
        assert!(matches!(next_notable(&m, id), JobEvent::Conflict { .. }));
        m.answer_conflict(
            id,
            ConflictResolution {
                answer,
                apply_to_all: false,
            },
        );
    }
    let report = finish(&m, id);

    assert_eq!(fs::read(dest.join("a")).unwrap(), b"old");
    assert_eq!(fs::read(dest.join("b")).unwrap(), b"new");
    assert_eq!((report.files_done, report.skipped), (1, 1));
}

#[test]
fn conflict_cancel_answer_cancels_job() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("src/a"), tmp.path().join("src/b"));
    write(&a, b"new");
    write(&b, b"new");
    let dest = tmp.path().join("dest");
    write(&dest.join("a"), b"old");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&a, &b], &dest), ConflictPolicy::Ask);
    assert!(matches!(next_notable(&m, id), JobEvent::Conflict { .. }));
    m.answer_conflict(
        id,
        ConflictResolution {
            answer: ConflictAnswer::Cancel,
            apply_to_all: false,
        },
    );
    let report = finish(&m, id);

    assert!(report.cancelled);
    assert_eq!(names(&dest), ["a"]);
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"old");
}

#[test]
fn rename_new_picks_next_free_number() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src/a.txt");
    write(&src, b"newest");
    let dest = tmp.path().join("dest");
    write(&dest.join("a.txt"), b"first");
    write(&dest.join("a (1).txt"), b"second");

    run_ok(copy(&[&src], &dest), ConflictPolicy::RenameNew);

    assert_eq!(names(&dest), ["a (1).txt", "a (2).txt", "a.txt"]);
    assert_eq!(fs::read(dest.join("a (2).txt")).unwrap(), b"newest");
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"first");
}

#[test]
fn overwrite_if_newer_compares_modification_times() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let dest = tmp.path().join("dest");
    write(&src.join("newer"), b"src");
    write(&src.join("older"), b"src");
    write(&dest.join("newer"), b"dest");
    write(&dest.join("older"), b"dest");
    age(&dest.join("newer"), 3600);
    age(&src.join("older"), 3600);
    let (newer, older) = (src.join("newer"), src.join("older"));

    let report = run_ok(
        copy(&[&newer, &older], &dest),
        ConflictPolicy::OverwriteIfNewer,
    );

    assert_eq!(fs::read(dest.join("newer")).unwrap(), b"src");
    assert_eq!(fs::read(dest.join("older")).unwrap(), b"dest");
    assert_eq!((report.files_done, report.skipped), (1, 1));
}

#[test]
fn file_over_directory_is_an_error_not_an_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src/x");
    write(&src, b"file");
    let dest = tmp.path().join("dest");
    write(&dest.join("x/keep"), b"keep");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&src], &dest), ConflictPolicy::Overwrite);
    let (path, message) = expect_error(&m, id, ErrorAnswer::Skip);
    let report = finish(&m, id);

    assert_eq!(path, src);
    assert!(message.contains("is a directory"), "{message}");
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.skipped, 1);
    assert_eq!(fs::read(dest.join("x/keep")).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn symlinks_are_recreated_not_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src.join("target.txt"), b"target");
    symlink("target.txt", src.join("link")).unwrap();
    symlink("/nonexistent/dangling", src.join("dangling")).unwrap();
    let outside = tmp.path().join("outside");
    write(&outside.join("big"), &[1u8; 100]);
    symlink(&outside, src.join("dirlink")).unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();

    let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);

    let out = dest.join("src");
    assert_eq!(
        fs::read_link(out.join("link")).unwrap(),
        Path::new("target.txt")
    );
    assert_eq!(
        fs::read_link(out.join("dangling")).unwrap(),
        Path::new("/nonexistent/dangling")
    );
    assert_eq!(fs::read_link(out.join("dirlink")).unwrap(), outside);
    assert!(
        fs::symlink_metadata(out.join("dirlink"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!((report.files_done, report.bytes_done), (4, 6));
}

#[cfg(unix)]
#[test]
fn special_files_are_skipped_with_an_error_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src.join("regular"), b"r");
    let _listener = std::os::unix::net::UnixListener::bind(src.join("socket")).unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();

    let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(names(&dest.join("src")), ["regular"]);
    assert_eq!(report.skipped, 1);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].0, src.join("socket"));
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn copies_non_utf8_names() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9 \xff.txt");
    let dir = tmp.path().join(std::ffi::OsStr::from_bytes(b"d\xfe"));
    write(&dir.join(name), b"bytes");
    let dest = tmp.path().join("dest");

    run_ok(copy(&[&dir], &dest), ConflictPolicy::Ask);

    assert_eq!(fs::read(dest.join(name)).unwrap(), b"bytes");
}

#[test]
fn missing_source_error_round_trip_with_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let present = tmp.path().join("present");
    let late = tmp.path().join("late");
    write(&present, b"p");
    let dest = tmp.path().join("dest");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&present, &late], &dest), ConflictPolicy::Ask);
    match next_notable(&m, id) {
        JobEvent::Error { path, .. } => assert_eq!(path, late),
        other => panic!("expected Error, got {other:?}"),
    }
    write(&late, b"now here");
    m.answer_error(id, ErrorAnswer::Retry);
    let report = finish(&m, id);

    assert_eq!(names(&dest), ["late", "present"]);
    assert!(report.errors.is_empty());
    assert_eq!((report.files_done, report.skipped), (2, 0));
}

#[test]
fn skip_all_records_later_errors_without_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let missing: Vec<_> = (0..3)
        .map(|i| tmp.path().join(format!("missing{i}")))
        .collect();
    let ok = tmp.path().join("ok");
    write(&ok, b"ok");
    let dest = tmp.path().join("dest");
    let mut sources: Vec<&Path> = missing.iter().map(|p| p.as_path()).collect();
    sources.push(&ok);

    let mut m = JobManager::new();
    let id = m.submit(copy(&sources, &dest), ConflictPolicy::Ask);
    expect_error(&m, id, ErrorAnswer::SkipAll);
    let report = finish(&m, id);

    let failed: Vec<_> = report.errors.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(failed, missing);
    assert_eq!((report.skipped, report.files_done), (3, 1));
    assert!(!report.cancelled);
    assert_eq!(names(&dest), ["ok"]);
}

#[test]
fn abort_answer_stops_the_job() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let ok = tmp.path().join("ok");
    write(&ok, b"ok");
    let dest = tmp.path().join("dest");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&missing, &ok], &dest), ConflictPolicy::Ask);
    expect_error(&m, id, ErrorAnswer::Abort);
    let report = finish(&m, id);

    assert!(report.cancelled);
    assert_eq!(report.errors.len(), 1);
    assert!(names(&dest).is_empty());
}

#[test]
fn destination_under_a_regular_file_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a");
    write(&src, b"a");
    let blocker = tmp.path().join("blocker");
    write(&blocker, b"not a directory");
    let dest = blocker.join("sub/");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);
    let (path, message) = expect_error(&m, id, ErrorAnswer::Skip);
    let report = finish(&m, id);

    assert_eq!(path, dest);
    assert!(message.starts_with("cannot create directory"), "{message}");
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.files_done, 0);
}

#[test]
fn progress_events_are_throttled() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("many");
    fs::create_dir(&src).unwrap();
    for i in 0..2000 {
        fs::write(src.join(format!("f{i}")), b"x").unwrap();
    }
    let dest = tmp.path().join("dest");

    let (report, events) = run(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(report.files_done, 2000);
    // Start, phase change and final event are unthrottled; the rest are
    // at least 50 ms apart.
    let bound = 4 + report.elapsed.as_millis() / 50;
    let count = progresses(&events).len() as u128;
    assert!(
        count <= bound,
        "{count} progress events in {:?}",
        report.elapsed
    );
}

#[test]
fn copies_ten_thousand_files_and_a_deep_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let wide = tmp.path().join("wide");
    fs::create_dir(&wide).unwrap();
    for i in 0..10_000 {
        fs::write(wide.join(format!("file{i:05}")), b"").unwrap();
    }
    let deep = tmp.path().join("deep");
    let mut leaf = deep.clone();
    for _ in 0..300 {
        leaf.push("d");
    }
    write(&leaf.join("bottom"), b"bottom");
    let dest = tmp.path().join("dest");

    let started = Instant::now();
    let report = run_ok(copy(&[&wide, &deep], &dest), ConflictPolicy::Ask);

    assert_eq!(report.files_done, 10_001);
    assert_eq!(fs::read_dir(dest.join("wide")).unwrap().count(), 10_000);
    let copied_leaf = dest.join(leaf.strip_prefix(tmp.path()).unwrap());
    assert_eq!(fs::read(copied_leaf.join("bottom")).unwrap(), b"bottom");
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
#[cfg_attr(
    windows,
    ignore = "needs a sparse 4 GiB file; runner disk is too small"
)]
fn copies_sparse_file_larger_than_4_gib() {
    use std::io::{Seek, SeekFrom, Write};
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big");
    let size = (4u64 << 30) + 4096 + 3;
    let mut file = fs::File::create(&src).unwrap();
    file.write_all(b"head").unwrap();
    file.seek(SeekFrom::Start(size - 3)).unwrap();
    file.write_all(b"end").unwrap();
    drop(file);
    let dest = tmp.path().join("copy");

    let (report, events) = run(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(report.bytes_done, size);
    assert!(progresses(&events).iter().any(|p| p.bytes_total == size));
    assert_eq!(fs::metadata(&dest).unwrap().len(), size);
    let mut copied = fs::File::open(&dest).unwrap();
    let mut buf = [0u8; 4];
    std::io::Read::read_exact(&mut copied, &mut buf).unwrap();
    assert_eq!(&buf, b"head");
    copied.seek(SeekFrom::Start(size - 3)).unwrap();
    std::io::Read::read_exact(&mut copied, &mut buf[..3]).unwrap();
    assert_eq!(&buf[..3], b"end");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let allocated = fs::metadata(&dest).unwrap().blocks() * 512;
        // Only the chunks holding data are allocated.
        assert!(
            allocated < 4 << 20,
            "copy is not sparse: {allocated} bytes allocated"
        );
    }
}

#[test]
#[cfg_attr(windows, ignore = "needs more free disk than the runner has")]
fn cancel_stops_large_copy_quickly_and_leaves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("huge");
    fs::File::create(&src).unwrap().set_len(64 << 30).unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);
    loop {
        match next(&m) {
            JobEvent::Progress { progress, .. }
                if progress.phase == Phase::Running && progress.bytes_done > 0 =>
            {
                break;
            }
            JobEvent::Progress { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
    let cancelled_at = Instant::now();
    m.cancel(id);
    let report = finish(&m, id);

    assert!(cancelled_at.elapsed() < Duration::from_secs(1));
    assert!(report.cancelled);
    assert_eq!((report.files_done, report.bytes_done), (0, 0));
    assert!(names(&dest).is_empty(), "left behind: {:?}", names(&dest));
}

#[test]
fn active_lists_unfinished_jobs_with_labels() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a");
    write(&src, b"new");
    let dest = tmp.path().join("dest");
    write(&dest.join("a"), b"old");

    let mut m = JobManager::new();
    let id = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);
    let active = m.active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].0, id);
    assert_eq!(active[0].1, format!("Copy a → {}", dest.display()));
    assert!(matches!(next_notable(&m, id), JobEvent::Conflict { .. }));
    assert_eq!(m.active()[0].2.phase, Phase::Running);
    m.answer_conflict(
        id,
        ConflictResolution {
            answer: ConflictAnswer::Skip,
            apply_to_all: false,
        },
    );
    finish(&m, id);
    assert!(m.active().is_empty());
}

#[test]
fn describe_labels_jobs() {
    let a = Path::new("/x/a.txt");
    let b = Path::new("/x/b.txt");
    let dest = Path::new("/y");
    assert_eq!(describe(&copy(&[a], dest)), "Copy a.txt → /y");
    assert_eq!(describe(&mv(&[a, b], dest)), "Move 2 items → /y");
    assert_eq!(
        describe(&farm_core::jobs::JobSpec::Delete {
            paths: vec![a.into(), b.into()]
        }),
        "Delete 2 items"
    );
    assert_eq!(
        describe(&farm_core::jobs::JobSpec::Trash {
            paths: vec![a.into()]
        }),
        "Trash a.txt"
    );
}
