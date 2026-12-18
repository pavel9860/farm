//! OPS-002 move jobs: rename fast path, merging, cross-device fallback,
//! and source safety on failure.

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobManager};
use jobs_common::*;
use std::fs;

#[test]
fn single_source_to_missing_dest_is_renamed() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("old");
    write(&src, b"x");
    let dest = tmp.path().join("new");

    run_ok(mv(&[&src], &dest), ConflictPolicy::Ask);

    assert_eq!(names(tmp.path()), ["new"]);
}

#[test]
fn merge_keeps_source_directory_when_anything_was_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("moves"), b"m");
    write(&src.join("clash"), b"source");
    write(&src.join("sub/also_moves"), b"a");
    let dest = tmp.path().join("dest");
    write(&dest.join("d/clash"), b"dest");
    write(&dest.join("d/sub/existing"), b"e");

    let report = run_ok(mv(&[&src], &dest), ConflictPolicy::Skip);

    assert_eq!(names(&src), ["clash"]);
    assert_eq!(fs::read(src.join("clash")).unwrap(), b"source");
    assert_eq!(names(&dest.join("d")), ["clash", "moves", "sub"]);
    assert_eq!(names(&dest.join("d/sub")), ["also_moves", "existing"]);
    assert_eq!(fs::read(dest.join("d/clash")).unwrap(), b"dest");
    assert_eq!((report.files_done, report.skipped), (2, 1));
}

#[test]
fn merge_removes_source_directory_when_everything_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("a"), b"new");
    write(&src.join("sub/b"), b"b");
    let dest = tmp.path().join("dest");
    write(&dest.join("d/a"), b"old");
    fs::create_dir_all(dest.join("d/sub")).unwrap();

    run_ok(mv(&[&src], &dest), ConflictPolicy::Overwrite);

    assert!(!src.exists());
    assert_eq!(fs::read(dest.join("d/a")).unwrap(), b"new");
    assert_eq!(fs::read(dest.join("d/sub/b")).unwrap(), b"b");
}

#[test]
fn refuses_moving_directory_into_its_subdirectory() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("sub/f"), b"x");

    let report = run_ok(mv(&[&src], &src.join("sub")), ConflictPolicy::Ask);

    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].1.contains("into itself"));
    assert_eq!(names(&src.join("sub")), ["f"]);
}

#[test]
fn failed_placement_never_deletes_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("d");
    write(&src.join("x"), b"precious");
    write(&src.join("y"), b"y");
    let dest = tmp.path().join("dest");
    write(
        &dest.join("d/x/blocker"),
        b"a directory where the file would go",
    );

    let mut m = JobManager::new();
    let id = m.submit(mv(&[&src], &dest), ConflictPolicy::Overwrite);
    let (path, _) = expect_error(&m, id, ErrorAnswer::Skip);
    let report = finish(&m, id);

    assert_eq!(path, src.join("x"));
    assert_eq!(fs::read(src.join("x")).unwrap(), b"precious");
    assert_eq!(names(&src), ["x"]);
    assert_eq!(fs::read(dest.join("d/y")).unwrap(), b"y");
    assert_eq!(report.skipped, 1);
}

#[cfg(unix)]
mod unix {
    use super::jobs_common::*;
    use farm_core::jobs::{ConflictPolicy, JobEvent, JobManager, Phase};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    fn inode(path: &Path) -> u64 {
        std::os::unix::fs::MetadataExt::ino(&fs::symlink_metadata(path).unwrap())
    }

    fn device(path: &Path) -> u64 {
        std::os::unix::fs::MetadataExt::dev(&fs::metadata(path).unwrap())
    }

    /// A temporary directory on a different device than the system temp
    /// directory, if /dev/shm provides one.
    fn other_device_dir() -> Option<tempfile::TempDir> {
        let shm = Path::new("/dev/shm");
        if !shm.is_dir() || device(shm) == device(&std::env::temp_dir()) {
            eprintln!("skipping: /dev/shm is missing or on the same device as the temp dir");
            return None;
        }
        tempfile::tempdir_in(shm).ok()
    }

    #[test]
    fn same_device_move_renames_without_copying() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f");
        let dir = tmp.path().join("d");
        write(&file, b"12345");
        write(&dir.join("inner"), b"abc");
        let (file_ino, dir_ino) = (inode(&file), inode(&dir));
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();

        let report = run_ok(mv(&[&file, &dir], &dest), ConflictPolicy::Ask);

        assert_eq!(inode(&dest.join("f")), file_ino);
        assert_eq!(inode(&dest.join("d")), dir_ino);
        assert!(!file.exists() && !dir.exists());
        assert_eq!((report.files_done, report.bytes_done), (2, 8));
    }

    #[test]
    fn cross_device_move_copies_then_deletes() {
        use std::os::unix::fs::symlink;
        let Some(shm) = other_device_dir() else {
            return;
        };
        let src = shm.path().join("tree");
        write(&src.join("a.txt"), b"alpha");
        write(&src.join("sub/b.bin"), &[9u8; 5000]);
        fs::create_dir(src.join("sub/empty")).unwrap();
        symlink("a.txt", src.join("link")).unwrap();
        age(&src.join("a.txt"), 86_400);
        let a_mtime = mtime(&src.join("a.txt"));
        let lone = shm.path().join("lone");
        write(&lone, b"lone");
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("dest");

        let report = run_ok(mv(&[&src, &lone], &dest), ConflictPolicy::Ask);

        assert!(!src.exists() && !lone.exists());
        let out = dest.join("tree");
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(mtime(&out.join("a.txt")), a_mtime);
        assert_eq!(fs::read(out.join("sub/b.bin")).unwrap(), vec![9u8; 5000]);
        assert!(out.join("sub/empty").is_dir());
        assert_eq!(
            fs::read_link(out.join("link")).unwrap(),
            PathBuf::from("a.txt")
        );
        assert_eq!(fs::read(dest.join("lone")).unwrap(), b"lone");
        assert_eq!((report.files_done, report.bytes_done), (4, 5009));
        assert!(report.errors.is_empty());
    }

    #[test]
    fn cancelled_cross_device_move_keeps_the_source() {
        let Some(shm) = other_device_dir() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("huge");
        fs::File::create(&src).unwrap().set_len(64 << 30).unwrap();
        let dest = shm.path().join("dest");
        fs::create_dir(&dest).unwrap();

        let mut m = JobManager::new();
        let id = m.submit(mv(&[&src], &dest), ConflictPolicy::Ask);
        loop {
            if let JobEvent::Progress { progress, .. } = next(&m)
                && progress.phase == Phase::Running
                && progress.bytes_done > 0
            {
                break;
            }
        }
        let cancelled_at = Instant::now();
        m.cancel(id);
        let report = finish(&m, id);

        assert!(cancelled_at.elapsed() < Duration::from_secs(1));
        assert!(report.cancelled);
        assert_eq!(fs::metadata(&src).unwrap().len(), 64 << 30);
        assert!(names(&dest).is_empty(), "left behind: {:?}", names(&dest));
    }
}
