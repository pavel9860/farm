//! Folder bookmarks: digit keys, the hotlist operations, TOML round trip,
//! corrupt files ignored, atomic persistence.

use farm_core::bookmarks::{Bookmark, Bookmarks, FILE_NAME};
use farm_core::state::{StateWriter, read_text, write_atomic};
use std::fs;
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{s}"))
    } else {
        PathBuf::from(s)
    }
}

#[test]
fn add_assigns_the_lowest_free_digit_and_never_duplicates() {
    let mut b = Bookmarks::new();
    assert_eq!(b.add(p("/a")), 0);
    assert_eq!(b.add(p("/b")), 1);
    assert_eq!(b.add(p("/a")), 0, "already bookmarked");
    assert_eq!(b.items().len(), 2);
    assert_eq!(b.items()[0].key, Some(0));
    assert_eq!(b.items()[1].key, Some(1));
    b.remove(0);
    b.add(p("/c"));
    assert_eq!(b.by_key(0).unwrap().path, p("/c"), "freed digit is reused");
    for i in 0..12 {
        b.add(p(&format!("/many{i}")));
    }
    assert_eq!(b.items().len(), 14);
    assert!(b.items().iter().filter(|x| x.key.is_none()).count() >= 4);
}

#[test]
fn set_key_moves_the_digit_and_adds_unknown_paths() {
    let mut b = Bookmarks::new();
    b.add(p("/a"));
    b.set_key(5, p("/b"));
    assert_eq!(b.by_key(5).unwrap().path, p("/b"));
    b.set_key(5, p("/a"));
    assert_eq!(b.by_key(5).unwrap().path, p("/a"));
    assert_eq!(b.items()[1].key, None, "/b lost the digit");
    assert_eq!(b.items().len(), 2);
    assert_eq!(b.set_key(10, p("/x")), None);
}

#[test]
fn toml_round_trips_labels_keys_and_order() {
    let mut b = Bookmarks::new();
    b.add(p("/home/me/src"));
    b.set_label(0, "  sources  ");
    b.add(p("/with \"quotes\" and \\ back"));
    b.add(p("/etc"));
    b.set_key(7, p("/etc"));
    let text = b.to_toml();
    assert!(
        text.contains("[[bookmark]]\n"),
        "hand-editable layout:\n{text}"
    );
    let (back, skipped) = Bookmarks::from_toml(&text).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(back, b);
    assert_eq!(back.items()[0].label, "sources");
    assert_eq!(back.by_key(7).unwrap().path, p("/etc"));
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_paths_round_trip_as_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let raw = PathBuf::from(std::ffi::OsStr::from_bytes(b"/bad/\xff"));
    let mut b = Bookmarks::new();
    b.add(raw.clone());
    let text = b.to_toml();
    assert!(text.contains("path_bytes"), "{text}");
    let (back, _) = Bookmarks::from_toml(&text).unwrap();
    assert_eq!(back.items()[0].path, raw);
}

#[test]
fn invalid_entries_are_skipped_and_garbage_is_an_error() {
    let text = format!(
        r#"
[[bookmark]]
path = {ok:?}
key = 3
[[bookmark]]
path = "relative/path"
[[bookmark]]
label = "no path"
[[bookmark]]
path = {dup:?}
key = 3
[[bookmark]]
path = {ok:?}
[[bookmark]]
path = {big:?}
key = 42
"#,
        ok = p("/ok").display().to_string(),
        dup = p("/dup").display().to_string(),
        big = p("/big").display().to_string(),
    );
    let (b, skipped) = Bookmarks::from_toml(&text).unwrap();
    assert_eq!(skipped, 3);
    assert_eq!(
        b.items(),
        &[
            Bookmark {
                path: p("/ok"),
                label: String::new(),
                key: Some(3)
            },
            Bookmark {
                path: p("/dup"),
                label: String::new(),
                key: None
            },
            Bookmark {
                path: p("/big"),
                label: String::new(),
                key: None
            },
        ]
    );
    assert!(Bookmarks::from_toml("this is [not toml").is_err());
    assert!(Bookmarks::from_toml("bookmark = 5").is_err());
    assert_eq!(Bookmarks::from_toml("").unwrap().0, Bookmarks::new());
}

#[test]
fn persisted_through_the_writer_without_leftover_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("farm").join(FILE_NAME);
    let mut b = Bookmarks::new();
    b.add(p("/one"));
    {
        let writer = StateWriter::new().unwrap();
        writer.save(file.clone(), b.to_toml().into_bytes());
        b.add(p("/two"));
        writer.save(file.clone(), b.to_toml().into_bytes());
    }
    let text = read_text(&file).unwrap().unwrap();
    assert_eq!(Bookmarks::from_toml(&text).unwrap().0, b);
    let names: Vec<_> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [FILE_NAME]);
}

#[test]
fn a_failed_write_keeps_the_old_file_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join(FILE_NAME);
    write_atomic(&target, b"old").unwrap();
    // A directory where the file should be: the rename fails.
    let blocked = dir.path().join("blocked");
    fs::create_dir_all(blocked.join("inner")).unwrap();
    assert!(write_atomic(&blocked, b"new").is_err());
    assert_eq!(fs::read(&target).unwrap(), b"old");
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert!(Path::new(&blocked).is_dir());
}
