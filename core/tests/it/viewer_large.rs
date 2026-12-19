//! VWR-001: multi-gigabyte files are navigated without reading them whole.

use farm_core::viewer::{FileViewer, LINE_CAP, ViewMode};
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

const SIZE: u64 = 5 * 1024 * 1024 * 1024;

/// A sparse 5 GiB file: text lines at both ends, a hole of NULs in between
/// (rendered as soft-split rows of `␀`).
fn sparse_file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let path = dir.path().join("big.log");
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    for i in 0..2000 {
        writeln!(f, "head {i:05}").unwrap();
    }
    let tail = b"\ntail one\ntail two\n";
    f.set_len(SIZE).unwrap();
    f.seek(SeekFrom::Start(SIZE - tail.len() as u64)).unwrap();
    f.write_all(tail).unwrap();
    path
}

#[test]
#[cfg_attr(
    windows,
    ignore = "NTFS files are not sparse by default; reads are zero-filled and slow"
)]
fn sparse_five_gib_file_opens_ends_and_jumps_fast() {
    let dir = tempfile::tempdir().unwrap();
    let path = sparse_file(&dir);

    let started = Instant::now();
    let mut v = FileViewer::open(&path).unwrap();
    v.end(24).unwrap();
    let end_top = v.top();
    v.goto_percent(50).unwrap();
    let mid_top = v.top();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_millis(200), "took {elapsed:?}");

    assert_eq!(v.mode(), ViewMode::Text { wrap: false });
    assert_eq!(v.len(), SIZE);
    // 2.5 GiB is a multiple of LINE_CAP inside the NUL run: a soft break.
    assert_eq!(mid_top % LINE_CAP, 0);
    assert_eq!(mid_top, SIZE / 2);
    assert_eq!(v.position_percent(), 50);

    v.goto_offset(end_top).unwrap();
    let rows = v.visible(24, 80).unwrap();
    assert_eq!(rows.len(), 24);
    assert_eq!(rows[22].text, "tail one");
    assert_eq!(rows[23].text, "tail two");
    assert!(rows[0].text.chars().all(|c| c == '\u{2400}'));
    assert_eq!(v.position_percent(), 100);

    v.home();
    assert_eq!(v.visible(1, 80).unwrap()[0].text, "head 00000");
}

#[test]
fn wrap_and_hex_also_reach_the_end_of_a_sparse_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = sparse_file(&dir);
    let mut v = FileViewer::open(&path).unwrap();
    v.toggle_wrap().unwrap();
    v.visible(10, 80).unwrap();
    v.end(10).unwrap();
    assert_eq!(v.visible(10, 80).unwrap()[9].text, "tail two");
    v.toggle_hex().unwrap();
    v.end(2).unwrap();
    let rows = v.visible(2, 80).unwrap();
    assert_eq!(rows[1].offset, SIZE - 16);
    assert!(rows[1].text.ends_with("  il one.tail two."));
}
