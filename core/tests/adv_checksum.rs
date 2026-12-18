//! Adversarial tests for checksum verification: a checksum file that came
//! with a download decides which paths get opened.

use farm_core::checksum::{Algorithm, VerifyStatus, parse_checksum_file, verify};
use std::fs;
use std::sync::atomic::AtomicBool;
#[cfg(unix)]
use {farm_core::checksum::hash_file, std::sync::mpsc, std::time::Duration};

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn verify_text(dir: &std::path::Path, text: &[u8]) -> Vec<VerifyStatus> {
    let (lines, malformed) = parse_checksum_file(text);
    assert_eq!(malformed, 0);
    verify(
        dir,
        &lines,
        Algorithm::Sha256,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap()
}

#[test]
fn paths_outside_the_folder_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("download");
    fs::create_dir(&dir).unwrap();
    let outside = tmp.path().join("secret");
    fs::write(&outside, b"").unwrap();
    fs::write(dir.join("ok.bin"), b"").unwrap();
    let text = format!(
        "{EMPTY_SHA256}  ok.bin\n{EMPTY_SHA256}  ../secret\n{EMPTY_SHA256} *{}\n",
        outside.display()
    );

    let status = verify_text(&dir, text.as_bytes());

    assert_eq!(status[0], VerifyStatus::Ok);
    for s in &status[1..] {
        assert!(
            matches!(s, VerifyStatus::Error(_)),
            "a path outside the folder must not be read: {status:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_fifo_is_not_opened_for_hashing() {
    let tmp = tempfile::tempdir().unwrap();
    let fifo = tmp.path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let (tx, rx) = mpsc::channel();
    let path = fifo.clone();
    std::thread::spawn(move || {
        let r = hash_file(
            &path,
            Algorithm::Sha256,
            &AtomicBool::new(false),
            &mut |_| {},
        );
        let _ = tx.send(r.is_err());
    });
    let failed = rx.recv_timeout(Duration::from_secs(5));
    if failed.is_err() {
        // Unblock the stuck thread so the test process can exit.
        let _ = fs::OpenOptions::new().write(true).open(&fifo);
    }
    assert_eq!(failed, Ok(true), "hashing a FIFO must fail, not block");

    let text = format!("{EMPTY_SHA256}  pipe\n");
    let (tx, rx) = mpsc::channel();
    let dir = tmp.path().to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(verify_text(&dir, text.as_bytes()));
    });
    let status = rx.recv_timeout(Duration::from_secs(5));
    if status.is_err() {
        let _ = fs::OpenOptions::new().write(true).open(&fifo);
    }
    assert!(
        matches!(status.as_deref(), Ok([VerifyStatus::Error(_)])),
        "{status:?}"
    );
}
