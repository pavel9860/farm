//! Adversarial tests for the synchronous file helpers.

use farm_core::fileops::{numbered_name, rename_entry};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::{Arc, Barrier};
use std::thread;

/// `rename_entry` promises never to replace an existing entry. Race it
/// against another thread creating the destination: if both report
/// success, the other thread's file was silently destroyed.
#[test]
#[cfg_attr(
    windows,
    ignore = "possible Windows rename race; Windows gap, see PLAN.md"
)]
fn rename_entry_never_clobbers_a_concurrently_created_file() {
    let tmp = tempfile::tempdir().unwrap();
    let rounds = 3000;
    let mut clobbered = 0;
    for i in 0..rounds {
        let old = tmp.path().join(format!("old{i}"));
        let new = tmp.path().join(format!("new{i}"));
        fs::write(&old, b"renamed").unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let racer = {
            let new = new.clone();
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                // Spin until the moment the rename is likely in flight.
                for _ in 0..(i % 64) {
                    std::hint::spin_loop();
                }
                match OpenOptions::new().write(true).create_new(true).open(&new) {
                    Ok(mut f) => {
                        f.write_all(b"theirs").unwrap();
                        true
                    }
                    Err(_) => false,
                }
            })
        };
        barrier.wait();
        let renamed = rename_entry(&old, OsStr::new(&format!("new{i}"))).is_ok();
        let created = racer.join().unwrap();
        if renamed && created {
            // Both "won": whatever is at `new`, one of the two files is gone.
            let kept = fs::read(&new).unwrap();
            if kept != b"theirs" || !old.exists() {
                clobbered += 1;
            }
        }
    }
    assert_eq!(clobbered, 0, "{clobbered} of {rounds} rounds lost a file");
}

#[test]
fn numbered_names_never_exceed_name_max() {
    for name in [
        "x".repeat(255),
        format!("{}.txt", "y".repeat(251)),
        format!("a.{}", "e".repeat(253)),
        "é".repeat(127),
        format!("{}.tar.gz", "日".repeat(82)),
    ] {
        for n in [1u64, 9, 10, 12345, u64::MAX] {
            let out = numbered_name(OsStr::new(&name), n);
            assert!(out.len() <= 255, "{} bytes for {name:?} #{n}", out.len());
            let s = out.to_str().expect("still valid UTF-8");
            assert!(s.contains(&format!("({n})")), "{s:?}");
        }
    }
    // Short names are untouched.
    assert_eq!(numbered_name(OsStr::new("a.txt"), 2), "a (2).txt");
}
