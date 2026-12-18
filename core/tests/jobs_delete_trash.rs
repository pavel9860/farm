//! OPS-002 delete and trash jobs.

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobEvent, JobManager, JobSpec};
use jobs_common::*;
use std::fs;
use std::path::PathBuf;

fn delete(paths: &[PathBuf]) -> JobSpec {
    JobSpec::Delete {
        paths: paths.to_vec(),
    }
}

#[test]
fn deletes_trees_and_files_with_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = tmp.path().join("tree");
    write(&tree.join("a"), b"12");
    write(&tree.join("sub/b"), b"345");
    write(&tree.join("sub/deeper/empty"), b"");
    fs::create_dir(tree.join("emptydir")).unwrap();
    let file = tmp.path().join("file");
    write(&file, b"6789");

    let (report, events) = run(delete(&[tree, file]), ConflictPolicy::Ask);

    assert!(names(tmp.path()).is_empty());
    assert_eq!((report.files_done, report.bytes_done), (4, 9));
    let last = progresses(&events).pop().unwrap();
    assert_eq!((last.files_total, last.bytes_total), (4, 9));
}

#[cfg(unix)]
#[test]
fn delete_never_follows_symlinks() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    write(&outside.join("keep"), b"keep");
    let tree = tmp.path().join("tree");
    fs::create_dir(&tree).unwrap();
    symlink(&outside, tree.join("dirlink")).unwrap();
    symlink(outside.join("keep"), tree.join("filelink")).unwrap();
    let top_link = tmp.path().join("top_link");
    symlink(&outside, &top_link).unwrap();

    let report = run_ok(
        delete(&[tree.clone(), top_link.clone()]),
        ConflictPolicy::Ask,
    );

    assert!(!tree.exists() && fs::symlink_metadata(&top_link).is_err());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    assert_eq!(report.files_done, 3);
}

#[test]
fn delete_of_sparse_file_counts_bytes_beyond_4_gib() {
    let tmp = tempfile::tempdir().unwrap();
    let big = tmp.path().join("big");
    let size = 5u64 << 30;
    fs::File::create(&big).unwrap().set_len(size).unwrap();

    let report = run_ok(delete(std::slice::from_ref(&big)), ConflictPolicy::Ask);

    assert_eq!(report.bytes_done, size);
    assert!(!big.exists());
}

#[test]
fn delete_error_can_be_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let present = tmp.path().join("present");
    write(&present, b"x");

    let mut m = JobManager::new();
    let id = m.submit(
        delete(&[missing.clone(), present.clone()]),
        ConflictPolicy::Ask,
    );
    let (path, _) = expect_error(&m, id, ErrorAnswer::Skip);
    let report = finish(&m, id);

    assert_eq!(path, missing);
    assert!(!present.exists());
    assert_eq!(
        (report.files_done, report.skipped, report.errors.len()),
        (1, 1, 1)
    );
}

#[test]
fn cancel_unblocks_a_job_waiting_on_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let present = tmp.path().join("present");
    write(&present, b"x");

    let mut m = JobManager::new();
    let id = m.submit(delete(&[missing, present.clone()]), ConflictPolicy::Ask);
    assert!(matches!(next_notable(&m, id), JobEvent::Error { .. }));
    m.cancel(id);
    let report = finish(&m, id);

    assert!(report.cancelled);
    assert!(present.exists());
}

#[cfg(all(unix, not(target_os = "macos")))]
mod freedesktop {
    use super::jobs_common::write;
    use farm_core::jobs::trash::move_to_trash_with_home;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    fn info(trash: &Path, name: &str) -> String {
        fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap()
    }

    fn assert_deletion_date(record: &str) {
        let date = record
            .lines()
            .find_map(|l| l.strip_prefix("DeletionDate="))
            .unwrap();
        let shape: String = date
            .chars()
            .map(|c| if c.is_ascii_digit() { 'D' } else { c })
            .collect();
        assert_eq!(shape, "DDDD-DD-DDTDD:DD:DD");
    }

    #[test]
    fn trashes_into_home_trash_by_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("data/Trash");
        let item = tmp.path().join("my file.txt");
        write(&item, b"contents");
        let ino = fs::metadata(&item).unwrap().ino();

        let trashed = move_to_trash_with_home(&item, &trash).unwrap();

        assert_eq!(trashed, trash.join("files/my file.txt"));
        assert!(!item.exists());
        assert_eq!(fs::metadata(&trashed).unwrap().ino(), ino);
        let record = info(&trash, "my file.txt");
        let expected_path = format!(
            "Path={}/my%20file.txt",
            fs::canonicalize(tmp.path()).unwrap().display()
        );
        assert!(record.starts_with("[Trash Info]\n"), "{record}");
        assert!(record.lines().any(|l| l == expected_path), "{record}");
        assert_deletion_date(&record);
        let mode = fs::metadata(&trash).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn colliding_names_get_unique_trash_names() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        for dir in ["one", "two"] {
            let item = tmp.path().join(dir).join("same.txt");
            write(&item, dir.as_bytes());
            move_to_trash_with_home(&item, &trash).unwrap();
        }
        let files = trash.join("files");
        assert_eq!(fs::read(files.join("same.txt")).unwrap(), b"one");
        assert_eq!(fs::read(files.join("same (1).txt")).unwrap(), b"two");
        assert!(info(&trash, "same (1).txt").contains("/two/same.txt"));
    }

    #[test]
    fn trashes_directories_and_percent_encodes_raw_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let dir = tmp.path().join(std::ffi::OsStr::from_bytes(b"d\xff%"));
        write(&dir.join("inside"), b"x");

        let trashed = move_to_trash_with_home(&dir, &trash).unwrap();

        assert_eq!(fs::read(trashed.join("inside")).unwrap(), b"x");
        let record = fs::read_dir(trash.join("info"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .next()
            .unwrap();
        assert!(record.contains("/d%FF%25\n"), "{record}");
    }

    #[test]
    fn missing_item_is_an_error_and_leaves_no_record() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        assert!(move_to_trash_with_home(&tmp.path().join("nope"), &trash).is_err());
        assert!(
            !trash.join("info").exists() || fs::read_dir(trash.join("info")).unwrap().count() == 0
        );
    }

    #[test]
    fn other_device_uses_topdir_trash() {
        let shm = Path::new("/dev/shm");
        let tmp = tempfile::tempdir().unwrap();
        let home_trash = tmp.path().join("Trash");
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        if !shm.is_dir() || dev(shm) == dev(tmp.path()) {
            eprintln!("skipping: /dev/shm is missing or on the same device as the temp dir");
            return;
        }
        let work = tempfile::tempdir_in(shm).unwrap();
        let item = work.path().join("item");
        write(&item, b"x");

        let trashed = move_to_trash_with_home(&item, &home_trash).unwrap();

        let uid = fs::metadata(work.path()).unwrap().uid();
        let topdir_trash = shm.join(format!(".Trash-{uid}"));
        let name = trashed.file_name().unwrap().to_os_string();
        let info_file = topdir_trash
            .join("info")
            .join(format!("{}.trashinfo", name.to_string_lossy()));
        let record = fs::read_to_string(&info_file).unwrap();
        let _ = fs::remove_file(&trashed);
        let _ = fs::remove_file(&info_file);
        assert_eq!(trashed.parent().unwrap(), topdir_trash.join("files"));
        let original = fs::canonicalize(work.path()).unwrap().join("item");
        assert!(
            record.contains(&format!("Path={}", original.display())),
            "{record}"
        );
        assert!(!home_trash.exists());
    }
}
