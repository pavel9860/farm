//! Directory reading: the parent row, entry kinds (including symlinks),
//! sizes, hidden flags, permission bits, extensions, non-UTF-8 names.

use farm_core::entry::{EntryKind, PanelEntry, read_directory};
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

fn find<'a>(entries: &'a [PanelEntry], name: &str) -> &'a PanelEntry {
    entries
        .iter()
        .find(|e| e.file_name == name)
        .unwrap_or_else(|| panic!("{name} not listed"))
}

#[test]
fn first_row_is_the_parent_entry() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "abc").unwrap();
    let entries = read_directory(dir.path()).unwrap();

    let parent = &entries[0];
    assert!(parent.is_parent);
    assert_eq!(parent.name, "..");
    assert_eq!(parent.path, dir.path().parent().unwrap());
    assert!(parent.is_dir());
    assert_eq!(entries.iter().filter(|e| e.is_parent).count(), 1);
    assert_eq!(entries.len(), 2);
}

#[cfg(unix)]
#[test]
fn root_has_no_parent_row() {
    let entries = read_directory(std::path::Path::new("/")).unwrap();
    assert!(entries.iter().all(|e| !e.is_parent));
}

#[test]
fn files_and_directories_with_sizes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("five.bin"), b"12345").unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    let entries = read_directory(dir.path()).unwrap();

    let file = find(&entries, "five.bin");
    assert_eq!(file.kind, EntryKind::File);
    assert_eq!(file.size, 5);
    assert_eq!(file.path, dir.path().join("five.bin"));
    assert_eq!(file.name, "five.bin");
    assert!(file.modified.is_some());
    assert!(!file.is_dir());

    let sub = find(&entries, "sub");
    assert_eq!(sub.kind, EntryKind::Dir);
    assert!(sub.is_dir());
    assert!(!sub.is_parent);
}

#[test]
fn missing_directory_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_directory(&dir.path().join("nope")).is_err());
}

#[cfg(unix)]
#[test]
fn symlink_to_directory_counts_as_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("real")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
    let entries = read_directory(dir.path()).unwrap();

    let link = find(&entries, "link");
    assert_eq!(
        link.kind,
        EntryKind::Symlink {
            target: Some(dir.path().join("real")),
            target_is_dir: true,
            broken: false,
        }
    );
    assert!(link.is_dir(), "a symlink to a directory must be enterable");
}

#[cfg(unix)]
#[test]
fn symlink_to_file_reports_target_size_and_broken_links_are_flagged() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("data"), vec![0u8; 1000]).unwrap();
    std::os::unix::fs::symlink("data", dir.path().join("to_data")).unwrap();
    std::os::unix::fs::symlink("missing", dir.path().join("dangling")).unwrap();
    let entries = read_directory(dir.path()).unwrap();

    let to_data = find(&entries, "to_data");
    assert_eq!(to_data.size, 1000);
    assert!(!to_data.is_dir());
    assert!(matches!(
        to_data.kind,
        EntryKind::Symlink {
            broken: false,
            target_is_dir: false,
            ..
        }
    ));

    let dangling = find(&entries, "dangling");
    assert_eq!(
        dangling.kind,
        EntryKind::Symlink {
            target: Some(PathBuf::from("missing")),
            target_is_dir: false,
            broken: true,
        }
    );
    assert!(!dangling.is_dir());
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_name_keeps_exact_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let dir = tempfile::tempdir().unwrap();
    let raw = OsString::from_vec(b"caf\xe9.txt".to_vec());
    fs::write(dir.path().join(&raw), "x").unwrap();
    let entries = read_directory(dir.path()).unwrap();

    let entry = entries.iter().find(|e| e.file_name == raw).expect("listed");
    assert_eq!(entry.file_name.as_bytes(), b"caf\xe9.txt");
    assert_eq!(entry.name, "caf\u{FFFD}.txt");
    assert!(
        fs::metadata(&entry.path).is_ok(),
        "path must be usable as-is"
    );
    assert_eq!(entry.extension(), Some("txt"));
}

#[cfg(unix)]
#[test]
fn dot_files_are_hidden() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".hidden"), "").unwrap();
    fs::write(dir.path().join("shown"), "").unwrap();
    let entries = read_directory(dir.path()).unwrap();
    assert!(find(&entries, ".hidden").hidden);
    assert!(!find(&entries, "shown").hidden);
    assert!(!entries[0].hidden, "the parent row is never hidden");
}

#[cfg(unix)]
#[test]
fn permission_bits_are_recorded() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.sh");
    fs::write(&path, "").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o4754)).unwrap();
    let entries = read_directory(dir.path()).unwrap();
    assert_eq!(find(&entries, "script.sh").mode, Some(0o4754));
}

#[cfg(unix)]
#[test]
fn special_files_are_other() {
    let dir = tempfile::tempdir().unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(dir.path().join("sock")).unwrap();
    let entries = read_directory(dir.path()).unwrap();
    let sock = find(&entries, "sock");
    assert_eq!(sock.kind, EntryKind::Other);
    assert!(!sock.is_dir());
}

fn named(name: &str) -> PanelEntry {
    PanelEntry {
        name: name.to_owned(),
        file_name: OsString::from(name),
        path: PathBuf::from("/x").join(name),
        kind: EntryKind::File,
        size: 0,
        modified: None,
        mode: None,
        hidden: false,
        is_parent: false,
    }
}

#[test]
fn extension_rules() {
    assert_eq!(named("a.tar.gz").extension(), Some("gz"));
    assert_eq!(named("README").extension(), None);
    assert_eq!(named(".bashrc").extension(), None);
    assert_eq!(named("trailing.").extension(), None);
    assert_eq!(named(".config.toml").extension(), Some("toml"));
    let mut parent = named("..");
    parent.is_parent = true;
    assert_eq!(parent.extension(), None);
}
