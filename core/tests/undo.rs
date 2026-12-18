//! Undo journal: reversing trash, move, rename and new-folder steps
//! without ever replacing anything.

mod jobs_common;

use farm_core::fileops::{make_dir, rename_entry};
use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobEvent, JobManager, JobReport, JobSpec};
#[cfg(all(unix, not(target_os = "macos")))]
use farm_core::undo::UndoJournal;
use farm_core::undo::{UndoBatch, UndoOp};
use jobs_common::*;
use std::ffi::OsStr;
use std::fs;
#[cfg(unix)]
use std::path::Path;

fn undo(ops: Vec<UndoOp>) -> JobReport {
    let batch = UndoBatch {
        label: "test".into(),
        ops,
    };
    run_ok(JobSpec::Undo { batch }, ConflictPolicy::Overwrite)
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn trash_then_undo_restores_contents_metadata_and_drops_the_record() {
    use farm_core::jobs::trash::trash_with_home;
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let trash = tmp.path().join("Trash");
    let item = tmp.path().join("doc.txt");
    write(&item, b"contents");
    fs::set_permissions(&item, fs::Permissions::from_mode(0o640)).unwrap();
    age(&item, 3600);
    let before = mtime(&item);

    let op = trash_with_home(&item, &trash).unwrap();
    let UndoOp::Trashed { info_file, .. } = &op else {
        panic!("expected a Trashed step, got {op:?}");
    };
    let info_file = info_file.clone().unwrap();
    assert!(!item.exists() && info_file.exists());
    let mut journal = UndoJournal::default();
    journal.record("Trash doc.txt", vec![op]);
    let report = undo(journal.take_last().unwrap().ops);

    assert!(
        report.errors.is_empty() && report.undo.is_empty(),
        "{report:?}"
    );
    assert_eq!(fs::read(&item).unwrap(), b"contents");
    assert_eq!(mtime(&item), before);
    assert_eq!(
        fs::metadata(&item).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(!info_file.exists(), "trash record removed");
    assert!(names(&trash.join("files")).is_empty());
}

#[test]
fn move_job_records_one_step_per_renamed_item_and_undo_reverses_it() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src.join("dir/inner"), b"inner");
    write(&src.join("file"), b"file");
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();

    let report = run_ok(
        mv(&[&src.join("dir"), &src.join("file")], &dest),
        ConflictPolicy::Ask,
    );
    assert_eq!(
        report.undo,
        vec![
            UndoOp::Moved {
                from: src.join("dir"),
                to: dest.join("dir"),
            },
            UndoOp::Moved {
                from: src.join("file"),
                to: dest.join("file"),
            },
        ]
    );

    let back = undo(report.undo);
    assert!(back.errors.is_empty() && back.undo.is_empty(), "{back:?}");
    assert_eq!(fs::read(src.join("dir/inner")).unwrap(), b"inner");
    assert_eq!(fs::read(src.join("file")).unwrap(), b"file");
    assert!(names(&dest).is_empty());
}

#[test]
fn undoing_a_merge_moves_back_only_what_was_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src.join("d/moved"), b"moved");
    let dest = tmp.path().join("dest");
    write(&dest.join("d/already_there"), b"keep");

    let report = run_ok(mv(&[&src.join("d")], &dest), ConflictPolicy::Ask);
    assert!(!src.join("d").exists());
    let back = undo(report.undo);

    assert!(back.errors.is_empty(), "{back:?}");
    assert_eq!(names(&src.join("d")), ["moved"]);
    assert_eq!(names(&dest.join("d")), ["already_there"]);
}

#[cfg(unix)]
#[test]
fn cross_device_move_then_undo_restores_the_tree() {
    use std::os::unix::fs::MetadataExt;
    let shm = Path::new("/dev/shm");
    let tmp = tempfile::tempdir().unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if !shm.is_dir() || dev(shm) == dev(tmp.path()) {
        eprintln!("skipping: /dev/shm is missing or on the same device as the temp dir");
        return;
    }
    let other = tempfile::tempdir_in(shm).unwrap();
    let src = tmp.path().join("tree");
    write(&src.join("a"), b"a");
    write(&src.join("sub/b"), b"bb");
    fs::create_dir(src.join("empty")).unwrap();
    let dest = other.path().join("tree");

    let report = run_ok(mv(&[&src], &dest), ConflictPolicy::Ask);
    assert!(!src.exists() && dest.join("sub/b").exists());
    let whole = UndoOp::Moved {
        from: src.clone(),
        to: dest.clone(),
    };
    assert_eq!(report.undo, [whole]);

    let back = undo(report.undo);
    assert!(back.errors.is_empty() && back.undo.is_empty(), "{back:?}");
    assert_eq!(fs::read(src.join("a")).unwrap(), b"a");
    assert_eq!(fs::read(src.join("sub/b")).unwrap(), b"bb");
    assert!(src.join("empty").is_dir());
    assert!(!dest.exists());
}

#[cfg(unix)]
#[test]
fn partial_cross_device_move_then_undo_moves_back_only_what_moved() {
    use std::os::unix::fs::MetadataExt;
    let shm = Path::new("/dev/shm");
    let tmp = tempfile::tempdir().unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if !shm.is_dir() || dev(shm) == dev(tmp.path()) {
        eprintln!("skipping: /dev/shm is missing or on the same device as the temp dir");
        return;
    }
    let other = tempfile::tempdir_in(shm).unwrap();
    let src = tmp.path().join("tree");
    write(&src.join("a"), b"source a");
    write(&src.join("c"), b"c");
    write(&src.join("sub/b"), b"b");
    let dest = other.path().join("tree");
    write(&dest.join("a"), b"theirs");

    let report = run_ok(mv(&[&src], other.path()), ConflictPolicy::Skip);
    assert_eq!(report.skipped, 1);
    assert_eq!(
        report.undo,
        [
            UndoOp::Moved {
                from: src.join("c"),
                to: dest.join("c"),
            },
            UndoOp::Moved {
                from: src.join("sub"),
                to: dest.join("sub"),
            },
        ]
    );

    let back = undo(report.undo);
    assert!(back.errors.is_empty() && back.undo.is_empty(), "{back:?}");
    assert_eq!(names(&src), ["a", "c", "sub"]);
    assert_eq!(fs::read(src.join("sub/b")).unwrap(), b"b");
    assert_eq!(names(&dest), ["a"]);
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"theirs");
}

#[test]
fn rename_then_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old.txt");
    write(&old, b"x");
    let new = rename_entry(&old, OsStr::new("new.txt")).unwrap();

    let report = undo(vec![UndoOp::Renamed {
        from: old.clone(),
        to: new.clone(),
    }]);

    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(fs::read(&old).unwrap(), b"x");
    assert!(!new.exists());
}

#[test]
fn undo_is_refused_whole_when_an_original_path_is_occupied() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a, b"a");
    write(&b, b"b");
    let report = run_ok(mv(&[&a, &b], &dest), ConflictPolicy::Ask);
    write(&b, b"new b");

    let back = undo(report.undo.clone());

    assert_eq!(back.errors.len(), 1, "{back:?}");
    assert_eq!(back.errors[0].0, b);
    assert!(back.errors[0].1.contains("exists"), "{}", back.errors[0].1);
    assert_eq!(back.undo, report.undo, "every step stays undoable");
    assert!(!a.exists(), "nothing was moved back");
    assert_eq!(fs::read(&b).unwrap(), b"new b");
    assert_eq!(names(&dest), ["a", "b"]);
}

#[test]
fn undo_of_new_folders_removes_them_only_while_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let created = make_dir(&tmp.path().join("x/y")).unwrap();
    assert_eq!(created, [tmp.path().join("x"), tmp.path().join("x/y")]);
    let ops = |dirs: &[std::path::PathBuf]| {
        dirs.iter()
            .map(|p| UndoOp::Created { path: p.clone() })
            .collect::<Vec<_>>()
    };

    let report = undo(ops(&created));
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(!tmp.path().join("x").exists());

    let created = make_dir(&tmp.path().join("p/q")).unwrap();
    write(&tmp.path().join("p/q/file"), b"data");
    let mut m = JobManager::new();
    let batch = UndoBatch {
        label: "Make folder p/q".into(),
        ops: ops(&created),
    };
    let id = m.submit(JobSpec::Undo { batch }, ConflictPolicy::Ask);
    let (path, message) = expect_error(&m, id, ErrorAnswer::Skip);
    assert_eq!(path, tmp.path().join("p/q"));
    assert!(message.contains("not empty"), "{message}");
    let (path, _) = expect_error(&m, id, ErrorAnswer::Skip);
    assert_eq!(path, tmp.path().join("p"));
    let report = finish(&m, id);

    assert_eq!(fs::read(tmp.path().join("p/q/file")).unwrap(), b"data");
    assert_eq!(report.undo, ops(&created), "both steps stay undoable");
}

#[test]
fn cancelled_undo_keeps_the_steps_it_did_not_reverse() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("first")).unwrap();
    // Moving back needs `blocker/` as a folder, but it is a file: the
    // step fails with a question.
    write(&tmp.path().join("blocker"), b"file");
    write(&tmp.path().join("moved"), b"data");
    let ops = vec![
        UndoOp::Created {
            path: tmp.path().join("first"),
        },
        UndoOp::Moved {
            from: tmp.path().join("blocker/back"),
            to: tmp.path().join("moved"),
        },
    ];
    let mut m = JobManager::new();
    let batch = UndoBatch {
        label: "t".into(),
        ops: ops.clone(),
    };
    let id = m.submit(JobSpec::Undo { batch }, ConflictPolicy::Ask);
    assert!(matches!(next_notable(&m, id), JobEvent::Error { .. }));
    m.cancel(id);
    let report = finish(&m, id);

    assert!(report.cancelled);
    assert_eq!(report.undo, ops);
}
