//! ARC-001 tests (P0), scoped down this slice to ZIP only -- the spec's
//! "zip, 7z, tar, tar.gz at minimum" bar is not fully met yet; 7z/tar/
//! tar.gz are separate, not-yet-started work. Hierarchical browsing
//! (list one directory level at a time, not a flat dump) is implemented,
//! matching "using the same navigation ... commands as a real path."

use farm_core::archive::list_zip_dir;
use std::fs::File;
use std::io::Write;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn make_test_zip(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("farm_arc_{}_{}", tag, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.zip");
    let file = File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    zip.start_file("root_file.txt", opts).unwrap();
    zip.write_all(b"root content").unwrap();

    zip.add_directory("sub/", opts).unwrap();
    zip.start_file("sub/nested_file.txt", opts).unwrap();
    zip.write_all(b"nested content").unwrap();

    zip.start_file("sub/deeper/deep_file.txt", opts).unwrap();
    zip.write_all(b"deep content").unwrap();

    zip.finish().unwrap();
    path
}

#[test]
fn lists_root_level_entries_only_not_nested_ones() {
    let path = make_test_zip("root_level");
    let entries = list_zip_dir(&path, "").unwrap();

    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"root_file.txt"));
    assert!(
        names.contains(&"sub"),
        "the 'sub' directory should appear as one entry at root level"
    );
    assert!(
        !names.contains(&"nested_file.txt"),
        "nested_file.txt is inside sub/ and must not leak into the root listing"
    );
}

#[test]
fn lists_a_subdirectory_level_correctly() {
    let path = make_test_zip("sub_level");
    let entries = list_zip_dir(&path, "sub").unwrap();

    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"nested_file.txt"));
    assert!(names.contains(&"deeper"));
    assert!(
        !names.contains(&"root_file.txt"),
        "root_file.txt is not inside sub/ and must not appear in this level"
    );
}

#[test]
fn distinguishes_directories_from_files_in_the_listing() {
    let path = make_test_zip("kinds");
    let entries = list_zip_dir(&path, "").unwrap();
    let sub = entries.iter().find(|e| e.name == "sub").unwrap();
    let file = entries.iter().find(|e| e.name == "root_file.txt").unwrap();
    assert!(sub.is_dir);
    assert!(!file.is_dir);
}

#[test]
fn a_malformed_zip_reports_a_clean_error_not_a_partial_listing() {
    let dir = std::env::temp_dir().join(format!("farm_arc_bad_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("not_actually_a_zip.zip");
    std::fs::write(&path, b"this is not a valid zip file, just some text").unwrap();

    let result = list_zip_dir(&path, "");
    assert!(
        result.is_err(),
        "a malformed archive must error, not silently return a partial/empty listing"
    );
}
