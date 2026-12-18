//! OPS-001 synchronous helpers: mkdir, in-place rename, numbered names.

use farm_core::fileops::{free_numbered_path, make_dir, numbered_name, rename_entry};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;

#[test]
fn make_dir_creates_missing_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a/b/c");
    make_dir(&path).unwrap();
    assert!(path.is_dir());
}

#[test]
fn make_dir_refuses_existing_directory_and_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d");
    fs::create_dir(&dir).unwrap();
    assert_eq!(make_dir(&dir).unwrap_err().kind(), ErrorKind::AlreadyExists);
    let file = tmp.path().join("f");
    fs::write(&file, b"x").unwrap();
    assert_eq!(
        make_dir(&file).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
}

#[test]
fn rename_entry_renames_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old.txt");
    fs::write(&old, b"data").unwrap();
    let new = rename_entry(&old, OsStr::new("new.txt")).unwrap();
    assert_eq!(new, tmp.path().join("new.txt"));
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"data");
}

#[test]
fn rename_entry_renames_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("dir");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("inner"), b"x").unwrap();
    let new = rename_entry(&old, OsStr::new("renamed")).unwrap();
    assert_eq!(fs::read(new.join("inner")).unwrap(), b"x");
}

#[test]
fn rename_entry_changes_case_only() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("readme");
    fs::write(&old, b"x").unwrap();
    let new = rename_entry(&old, OsStr::new("README")).unwrap();
    let names: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![OsStr::new("README").to_os_string()]);
    assert_eq!(fs::read(new).unwrap(), b"x");
}

#[test]
fn rename_entry_never_replaces_another_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    let err = rename_entry(&a, OsStr::new("b")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(fs::read(&b).unwrap(), b"b");
}

#[cfg(unix)]
#[test]
fn rename_entry_never_replaces_a_hard_link_to_the_same_file() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::write(&a, b"a").unwrap();
    fs::hard_link(&a, &b).unwrap();
    let err = rename_entry(&a, OsStr::new("b")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);
    assert!(a.exists() && b.exists());
}

#[test]
fn rename_entry_rejects_invalid_names() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("f");
    fs::write(&old, b"x").unwrap();
    for bad in ["", ".", "..", "sub/name"] {
        let err = rename_entry(&old, OsStr::new(bad)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput, "name {bad:?}");
    }
    #[cfg(windows)]
    assert_eq!(
        rename_entry(&old, OsStr::new("sub\\name"))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert!(old.exists());
}

#[test]
fn rename_entry_to_same_name_is_a_no_op() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("same");
    fs::write(&old, b"x").unwrap();
    assert_eq!(rename_entry(&old, OsStr::new("same")).unwrap(), old);
    assert!(old.exists());
}

#[test]
fn rename_entry_reports_missing_source() {
    let tmp = tempfile::tempdir().unwrap();
    let err = rename_entry(&tmp.path().join("nope"), OsStr::new("x")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn rename_entry_accepts_non_utf8_names() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("plain");
    fs::write(&old, b"x").unwrap();
    let name = OsStr::from_bytes(b"caf\xe9");
    let new = rename_entry(&old, name).unwrap();
    assert_eq!(new.file_name(), Some(name));
    assert!(new.exists());
}

#[test]
fn numbered_name_inserts_counter_before_extension() {
    let cases = [
        ("a.txt", "a (1).txt"),
        ("archive.tar.gz", "archive.tar (1).gz"),
        (".bashrc", ".bashrc (1)"),
        ("Makefile", "Makefile (1)"),
    ];
    for (name, expected) in cases {
        assert_eq!(numbered_name(OsStr::new(name), 1), OsStr::new(expected));
    }
    assert_eq!(
        numbered_name(OsStr::new("a.txt"), 12),
        OsStr::new("a (12).txt")
    );
}

#[test]
fn free_numbered_path_skips_taken_names() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a (1).txt"), b"").unwrap();
    fs::create_dir(tmp.path().join("a (2).txt")).unwrap();
    let free = free_numbered_path(tmp.path(), OsStr::new("a.txt")).unwrap();
    assert_eq!(free, tmp.path().join("a (3).txt"));
}
