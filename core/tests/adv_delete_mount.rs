//! A delete never descends into another filesystem mounted inside the
//! tree. Needs permission to mount a tmpfs; skipped otherwise.
#![cfg(target_os = "linux")]

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, ErrorAnswer, JobEvent, JobManager, JobSpec};
use jobs_common::{TIMEOUT, write};
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

struct Mount<'a>(&'a Path);

impl Drop for Mount<'_> {
    fn drop(&mut self) {
        let _ = Command::new("umount").arg(self.0).status();
    }
}

#[test]
fn a_mounted_filesystem_inside_the_tree_is_not_emptied() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("victim");
    let mnt = root.join("sub/mnt");
    fs::create_dir_all(&mnt).unwrap();
    write(&root.join("sub/plain"), b"x");
    let mounted = Command::new("mount")
        .args(["-t", "tmpfs", "none"])
        .arg(&mnt)
        .output()
        .is_ok_and(|o| o.status.success());
    if !mounted {
        eprintln!("skipped: cannot mount a tmpfs here");
        return;
    }
    let _guard = Mount(&mnt);
    write(&mnt.join("precious"), b"keep");

    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Delete {
            paths: vec![root.clone()],
        },
        ConflictPolicy::Ask,
    );
    let mut asked: Vec<PathBuf> = Vec::new();
    loop {
        match m.wait_event(TIMEOUT).expect("delete job stalled") {
            JobEvent::Error { path, .. } => {
                asked.push(path);
                m.answer_error(id, ErrorAnswer::Skip);
            }
            JobEvent::Finished { .. } => break,
            _ => {}
        }
    }

    assert_eq!(fs::read(mnt.join("precious")).unwrap(), b"keep");
    assert!(!root.join("sub/plain").exists(), "the rest is deleted");
    assert_eq!(
        asked,
        std::slice::from_ref(&mnt),
        "only the mount point is reported"
    );
}

#[test]
fn a_bind_mount_of_the_same_filesystem_inside_the_tree_is_not_emptied() {
    let tmp = tempfile::tempdir().unwrap();
    let precious = tmp.path().join("precious");
    write(&precious.join("keep"), b"keep");
    let root = tmp.path().join("victim");
    let mnt = root.join("bind");
    fs::create_dir_all(&mnt).unwrap();
    let mounted = Command::new("mount")
        .arg("--bind")
        .arg(&precious)
        .arg(&mnt)
        .output()
        .is_ok_and(|o| o.status.success());
    if !mounted {
        eprintln!("skipped: cannot bind-mount here");
        return;
    }
    let _guard = Mount(&mnt);

    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Delete {
            paths: vec![root.clone()],
        },
        ConflictPolicy::Ask,
    );
    loop {
        match m.wait_event(TIMEOUT).expect("delete job stalled") {
            JobEvent::Error { .. } => m.answer_error(id, ErrorAnswer::Skip),
            JobEvent::Finished { .. } => break,
            _ => {}
        }
    }

    assert_eq!(fs::read(precious.join("keep")).unwrap(), b"keep");
}
