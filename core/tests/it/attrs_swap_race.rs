//! A directory swapped for a symbolic link while attributes are applied
//! recursively must never make the change reach the link's target.
#![cfg(unix)]

use farm_core::attrs::{AttrChange, apply};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

fn write(path: &Path, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Repeatedly replaces `root/sub` with a link to `outside` and back.
fn swapper(root: PathBuf, outside: PathBuf, stop: Arc<AtomicBool>) {
    let sub = root.join("sub");
    let parked = root.join("parked");
    while !stop.load(Ordering::Relaxed) {
        if fs::rename(&sub, &parked).is_ok() {
            let _ = symlink(&outside, &sub);
            thread::yield_now();
            let _ = fs::remove_file(&sub);
            let _ = fs::rename(&parked, &sub);
        }
        thread::yield_now();
    }
}

#[test]
fn swapping_a_directory_for_a_symlink_never_changes_files_outside() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    // The same names as inside, so a redirected path finds them.
    for i in 0..30 {
        write(&outside.join(format!("f{i}")), 0o600);
    }
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
    let change = AttrChange {
        set: 0o7777 & !0o6000,
        ..AttrChange::default()
    };
    let started = Instant::now();
    let mut rounds = 0;
    while rounds < 200 && started.elapsed() < Duration::from_secs(8) {
        rounds += 1;
        let root = tmp.path().join(format!("victim{rounds}"));
        for i in 0..30 {
            write(&root.join(format!("sub/f{i}")), 0o600);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (root, outside, stop) = (root.clone(), outside.clone(), Arc::clone(&stop));
            thread::spawn(move || swapper(root, outside, stop))
        };
        let _ = apply(
            std::slice::from_ref(&root),
            &change,
            true,
            &AtomicBool::new(false),
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
        assert_eq!(mode(&outside), 0o700, "round {rounds}: outside dir changed");
        for i in 0..30 {
            let m = mode(&outside.join(format!("f{i}")));
            assert_eq!(m, 0o600, "round {rounds}: outside f{i} changed to {m:o}");
        }
    }
    assert!(rounds >= 20, "only {rounds} rounds ran");
}

#[test]
fn a_symlink_given_directly_is_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("target");
    write(&target, 0o600);
    let link = tmp.path().join("link");
    symlink(&target, &link).unwrap();
    let change = AttrChange {
        set: 0o077,
        ..AttrChange::default()
    };
    let report = apply(&[link], &change, true, &AtomicBool::new(false)).unwrap();
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(mode(&target), 0o600);
}

#[test]
fn modification_times_keep_nanoseconds_and_dates_before_1970() {
    use std::time::{SystemTime, UNIX_EPOCH};
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("f");
    write(&file, 0o644);
    for mtime in [
        UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789),
        UNIX_EPOCH - Duration::new(86_400, 250_000_000),
    ] {
        let change = AttrChange {
            mtime: Some(mtime),
            ..AttrChange::default()
        };
        let report = apply(
            std::slice::from_ref(&file),
            &change,
            false,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(report.errors.is_empty(), "{report:?}");
        let got: SystemTime = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(got, mtime);
    }
}
