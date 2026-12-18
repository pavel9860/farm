//! Panels browsing archives: entering, moving around, leaving with the
//! cursor on the archive, nested archives and locations of rows.

mod vfs_common;

use farm_core::panel::{EnterResult, PanelState};
use farm_core::sort::SortMode;
use farm_core::vfs::{Compression, Location, VPath, Vfs};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use vfs_common::*;

fn names(p: &PanelState) -> Vec<String> {
    p.entries().map(|e| e.name.clone()).collect()
}

fn open(vfs: &Vfs, panel: &mut PanelState, archive: Location) {
    let backend = vfs.backend(&archive, &AtomicBool::new(false)).unwrap();
    panel.open_archive(archive, backend).unwrap();
}

#[test]
fn enter_navigate_and_leave_an_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let a = write(tmp.path(), "t.zip", &zip(&sample()));
    write(tmp.path(), "other.txt", b"x");
    let vfs = Vfs::default();
    let mut p = PanelState::open(tmp.path(), SortMode::default()).unwrap();
    let host = p.cwd().to_path_buf();
    assert!(p.select_name(OsStr::new("t.zip")));
    open(&vfs, &mut p, Location::Local(a.clone()));
    assert!(p.is_archive());
    assert_eq!(p.cwd(), a.as_path());
    assert_eq!(p.host_dir(), host.as_path());
    assert_eq!(p.location().to_string(), format!("{}:/", a.display()));
    assert_eq!(names(&p), ["..", "docs", "top.txt"]);

    assert!(p.select_name(OsStr::new("docs")));
    assert_eq!(p.enter_cursor().unwrap(), EnterResult::ChangedDir);
    assert_eq!(p.cwd(), a.join("docs"));
    assert_eq!(names(&p), ["..", "deep", "link", "readme.txt"]);
    let link = p.entries().find(|e| e.name == "link").unwrap();
    assert!(!link.is_dir(), "links are never followed");
    assert!(p.select_name(OsStr::new("readme.txt")));
    let EnterResult::OpenFile(path) = p.enter_cursor().unwrap() else {
        panic!("a file is handed back");
    };
    assert_eq!(
        p.location_of(&path),
        Location::Archive {
            archive: Box::new(Location::Local(a.clone())),
            inner: VPath::parse("docs/readme.txt").unwrap(),
        }
    );
    p.select_all();
    let targets: Vec<String> = p.target_locations().iter().map(|l| l.to_string()).collect();
    assert_eq!(
        targets,
        [
            format!("{}:/docs/deep", a.display()),
            format!("{}:/docs/link", a.display()),
            format!("{}:/docs/readme.txt", a.display()),
        ]
    );

    assert!(p.refresh().unwrap().is_empty());
    p.go_parent().unwrap();
    assert_eq!(p.cursor_entry().unwrap().name, "docs");
    assert!(p.is_archive());
    p.go_parent().unwrap();
    assert!(!p.is_archive());
    assert_eq!(p.cwd(), host.as_path());
    assert_eq!(p.cursor_entry().unwrap().name, "t.zip");
    assert_eq!(p.location(), Location::Local(host.clone()));
}

#[test]
fn nested_archives_and_jumping_out() {
    let tmp = tempfile::tempdir().unwrap();
    let inner = zip(&sample());
    let outer = compress(
        &tar(&[Member::Dir("sub"), Member::File("sub/in.zip", inner)]),
        Compression::Gzip,
    );
    let a = write(tmp.path(), "o.tar.gz", &outer);
    let vfs = Vfs::default();
    let mut p = PanelState::open(tmp.path(), SortMode::default()).unwrap();
    open(&vfs, &mut p, Location::Local(a.clone()));
    p.change_dir(Path::new("sub")).unwrap();
    assert!(p.select_name(OsStr::new("in.zip")));
    let entry = p.cursor_entry().unwrap().path.clone();
    let nested = p.location_of(&entry);
    open(&vfs, &mut p, nested.clone());
    assert_eq!(p.cwd(), a.join("sub/in.zip"));
    assert_eq!(
        p.location().to_string(),
        format!("{}:/sub/in.zip:/", a.display())
    );
    p.change_dir(Path::new("docs/deep")).unwrap();
    assert_eq!(names(&p), ["..", "inner.txt"]);
    let file = p.entries().nth(1).unwrap().path.clone();
    let loc = p.location_of(&file);
    let mut data = String::new();
    std::io::Read::read_to_string(&mut vfs.open(&loc).unwrap(), &mut data).unwrap();
    assert_eq!(data, "deep data");

    // `..` out of the nested archive's root lands on it in the outer one.
    p.change_dir(Path::new("../..")).unwrap();
    p.go_parent().unwrap();
    assert_eq!(p.cwd(), a.join("sub"));
    assert_eq!(p.cursor_entry().unwrap().name, "in.zip");
    assert_eq!(p.location().to_string(), format!("{}:/sub", a.display()));

    // An absolute jump leaves every archive.
    p.change_dir(tmp.path()).unwrap();
    assert!(!p.is_archive());
    assert_eq!(p.cursor_entry().unwrap().name, "o.tar.gz");
}

#[test]
fn missing_folders_and_vanished_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let a = write(tmp.path(), "t.tar", &tar(&sample()));
    let vfs = Vfs::default();
    let mut p = PanelState::open(tmp.path(), SortMode::default()).unwrap();
    open(&vfs, &mut p, Location::Local(a.clone()));
    assert!(p.change_dir(Path::new("nope")).is_err());
    assert!(p.change_dir(Path::new("top.txt")).is_err());
    assert_eq!(p.cwd(), a.as_path(), "nothing changes on failure");
    std::fs::remove_file(&a).unwrap();
    let report = p.refresh().unwrap();
    assert!(report.relocated.is_some());
    assert!(!p.is_archive());
    assert_eq!(p.cwd(), std::path::absolute(tmp.path()).unwrap());
}
