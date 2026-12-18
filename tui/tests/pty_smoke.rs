//! Launches the built `farm` binary in a pseudo-terminal and drives it
//! with real key sequences: enter a folder, make a folder, quit.

#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

const ENTER_ALT_SCREEN: &[u8] = b"\x1b[?1049h";
const LEAVE_ALT_SCREEN: &[u8] = b"\x1b[?1049l";

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

#[test]
fn make_folder_and_quit_in_a_real_terminal() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("skipped: python3 is needed to drive the pseudo-terminal");
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("root");
    fs::create_dir_all(root.join("sub")).unwrap();
    let cwd_file = work.path().join("cwd");
    let transcript = work.path().join("transcript");
    let driver = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/pty_drive.py");

    let out = Command::new("python3")
        .arg("-I")
        .arg(&driver)
        .arg(env!("CARGO_BIN_EXE_farm"))
        .arg(&root)
        .arg(&cwd_file)
        .arg(&transcript)
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let output = fs::read(&transcript).unwrap_or_default();
    let shown = String::from_utf8_lossy(&output);
    assert!(
        out.status.success(),
        "driver failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(status, "0", "farm exit status; output:\n{shown}");

    assert!(root.join("sub/newdir").is_dir(), "folder created");
    let cwd = fs::read_to_string(&cwd_file).unwrap();
    assert_eq!(Path::new(&cwd), root.join("sub").canonicalize().unwrap());

    let entered = rfind(&output, ENTER_ALT_SCREEN).expect("entered the alternate screen");
    let left = rfind(&output, LEAVE_ALT_SCREEN).expect("left the alternate screen");
    assert!(left > entered, "terminal restored after the last redraw");
    assert!(!shown.contains("panicked"), "{shown}");
}
