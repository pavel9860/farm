//! VWR-001: F3 viewer rendering, decoding, navigation and reload.

use farm_core::viewer::{Encoding, FileViewer, LINE_CAP, ViewMode, ViewRow};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use tempfile::TempDir;

fn file(content: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, content).unwrap();
    (dir, path)
}

fn texts(rows: &[ViewRow]) -> Vec<&str> {
    rows.iter().map(|r| r.text.as_str()).collect()
}

/// 100 lines of exactly 8 bytes: line k starts at offset 8k.
fn hundred_lines() -> Vec<u8> {
    (0..100)
        .map(|i| format!("line{i:03}\n"))
        .collect::<String>()
        .into_bytes()
}

#[test]
fn empty_file_is_safe_everywhere() {
    let (_d, path) = file(b"");
    let mut v = FileViewer::open(&path).unwrap();
    assert!(v.is_empty());
    assert_eq!(v.mode(), ViewMode::Text { wrap: false });
    assert!(v.visible(10, 10).unwrap().is_empty());
    v.end(10).unwrap();
    v.end(0).unwrap();
    v.goto_percent(50).unwrap();
    v.goto_percent(100).unwrap();
    v.goto_offset(12345).unwrap();
    v.scroll_lines(5).unwrap();
    v.scroll_lines(-5).unwrap();
    v.page(3, 0).unwrap();
    v.scroll_cols(-3);
    assert_eq!(v.top(), 0);
    assert_eq!(v.position_percent(), 100);
    v.toggle_wrap().unwrap();
    v.end(3).unwrap();
    assert!(v.visible(3, 3).unwrap().is_empty());
    v.toggle_hex().unwrap();
    v.end(3).unwrap();
    assert!(v.visible(3, 80).unwrap().is_empty());
}

#[test]
fn zero_height_or_width_renders_nothing() {
    let (_d, path) = file(b"abc\n");
    let mut v = FileViewer::open(&path).unwrap();
    assert!(v.visible(0, 80).unwrap().is_empty());
    assert!(v.visible(5, 0).unwrap().is_empty());
    v.toggle_wrap().unwrap();
    assert!(v.visible(5, 0).unwrap().is_empty());
}

#[test]
fn trailing_newline_does_not_add_a_row_and_its_absence_loses_nothing() {
    let (_d, with) = file(b"a\nb\n");
    let (_e, without) = file(b"a\nb");
    for path in [with, without] {
        let mut v = FileViewer::open(&path).unwrap();
        let rows = v.visible(10, 10).unwrap();
        assert_eq!(texts(&rows), ["a", "b"]);
        assert_eq!(rows[1].offset, 2);
    }
}

#[test]
fn crlf_endings_are_hidden_but_lone_cr_is_visible() {
    let (_d, path) = file(b"one\r\ntwo\r\nx\ry\r\n");
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(
        texts(&v.visible(10, 20).unwrap()),
        ["one", "two", "x\u{240D}y"]
    );
}

#[test]
fn tabs_expand_to_eight_column_stops_and_controls_are_visible() {
    let (_d, path) = file(b"a\tb\n\tc\n\x01\x1b\x7f\xc2\x85\n");
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(
        texts(&v.visible(10, 40).unwrap()),
        ["a       b", "        c", "\u{2401}\u{241B}\u{2421}\u{2426}"]
    );
}

#[test]
fn utf8_bom_is_skipped() {
    let (_d, path) = file(b"\xEF\xBB\xBFhi\nthere\n");
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(v.encoding(), Encoding::Utf8Bom);
    assert_eq!(v.top(), 3);
    assert_eq!(texts(&v.visible(10, 20).unwrap()), ["hi", "there"]);
}

fn utf16(le: bool, s: &str) -> Vec<u8> {
    let mut out = if le {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for u in s.encode_utf16() {
        out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    out
}

#[test]
fn utf16_files_decode_in_both_byte_orders() {
    let text = "héllo\r\nwörld 😀\nlast";
    for (le, enc) in [(true, Encoding::Utf16Le), (false, Encoding::Utf16Be)] {
        let (_d, path) = file(&utf16(le, text));
        let mut v = FileViewer::open(&path).unwrap();
        assert_eq!(v.encoding(), enc);
        assert_eq!(
            v.mode(),
            ViewMode::Text { wrap: false },
            "NULs in UTF-16 are not binary"
        );
        let rows = v.visible(10, 40).unwrap();
        assert_eq!(texts(&rows), ["héllo", "wörld 😀", "last"]);
        assert!(!v.screen_lossy());
        v.end(1).unwrap();
        assert_eq!(texts(&v.visible(1, 40).unwrap()), ["last"]);
    }
}

#[test]
fn utf16_odd_trailing_byte_is_flagged_lossy() {
    let mut bytes = utf16(true, "ab");
    bytes.push(0x41);
    let (_d, path) = file(&bytes);
    let mut v = FileViewer::open(&path).unwrap();
    let rows = v.visible(5, 10).unwrap();
    assert_eq!(texts(&rows), ["ab\u{FFFD}"]);
    assert!(rows[0].lossy && v.screen_lossy());
}

#[test]
fn invalid_utf8_is_flagged_only_for_the_rows_on_screen() {
    let mut content = b"bad \xff byte\n".to_vec();
    content.extend_from_slice(&hundred_lines());
    let (_d, path) = file(&content);
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(v.encoding(), Encoding::Utf8);
    let rows = v.visible(3, 40).unwrap();
    assert_eq!(rows[0].text, "bad \u{FFFD} byte");
    assert!(rows[0].lossy && !rows[1].lossy);
    assert!(v.screen_lossy());
    v.scroll_lines(1).unwrap();
    v.visible(3, 40).unwrap();
    assert!(!v.screen_lossy());
}

#[test]
fn nul_in_first_8k_opens_in_hex_mode() {
    let mut content = b"MZ\x00\x01".to_vec();
    content.extend_from_slice(b"Hello, hex dump!ABC");
    let (_d, path) = file(&content);
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(v.mode(), ViewMode::Hex);
    let rows = v.visible(5, 80).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].text,
        "0000000000: 4D 5A 00 01 48 65 6C 6C  6F 2C 20 68 65 78 20 64  MZ..Hello, hex d"
    );
    assert_eq!(rows[1].offset, 16);
    assert!(
        rows[1]
            .text
            .starts_with("0000000010: 75 6D 70 21 41 42 43    ")
    );
    assert!(rows[1].text.ends_with("  ump!ABC"));
    v.toggle_hex().unwrap();
    assert_eq!(v.mode(), ViewMode::Text { wrap: false });
}

#[test]
fn nul_after_the_sniff_window_stays_text() {
    let mut content = vec![b'a'; 9000];
    content.push(0);
    let (_d, path) = file(&content);
    assert_eq!(
        FileViewer::open(&path).unwrap().mode(),
        ViewMode::Text { wrap: false }
    );
}

#[test]
fn horizontal_scroll_slices_by_display_columns() {
    let (_d, path) = file("0123456789\n中文字符\n".as_bytes());
    let mut v = FileViewer::open(&path).unwrap();
    v.scroll_cols(3);
    assert_eq!(texts(&v.visible(5, 4).unwrap()), ["3456", " 字 "]);
    v.scroll_cols(-100);
    assert_eq!(v.left_col(), 0);
    assert_eq!(texts(&v.visible(5, 4).unwrap()), ["0123", "中文"]);
}

#[test]
fn wrap_counts_cjk_as_two_columns_and_combining_as_zero() {
    let (_d, path) = file("中文字符abc\ne\u{301}e\u{301}e\u{301}x\n".as_bytes());
    let mut v = FileViewer::open(&path).unwrap();
    v.toggle_wrap().unwrap();
    assert_eq!(v.mode(), ViewMode::Text { wrap: true });
    let rows = v.visible(10, 5).unwrap();
    assert_eq!(
        texts(&rows),
        ["中文", "字符a", "bc", "e\u{301}e\u{301}e\u{301}x"]
    );
    assert_eq!(rows[1].offset, 6);
}

#[test]
fn wrap_mode_scrolls_by_screen_rows() {
    let (_d, path) = file(b"abcdefghij\nxy\n");
    let mut v = FileViewer::open(&path).unwrap();
    v.toggle_wrap().unwrap();
    assert_eq!(texts(&v.visible(2, 4).unwrap()), ["abcd", "efgh"]);
    v.scroll_lines(1).unwrap();
    assert_eq!(texts(&v.visible(2, 4).unwrap()), ["efgh", "ij"]);
    assert_eq!(v.top(), 0, "top stays a logical line start");
    v.scroll_lines(5).unwrap();
    assert_eq!(texts(&v.visible(2, 4).unwrap()), ["ij", "xy"]);
    v.scroll_lines(-1).unwrap();
    assert_eq!(texts(&v.visible(2, 4).unwrap()), ["efgh", "ij"]);
    v.end(3).unwrap();
    assert_eq!(texts(&v.visible(3, 4).unwrap()), ["efgh", "ij", "xy"]);
    v.goto_offset(9).unwrap();
    assert_eq!(texts(&v.visible(1, 4).unwrap()), ["ij"]);
}

#[test]
fn navigation_clamps_and_snaps_to_line_starts() {
    let (_d, path) = file(&hundred_lines());
    let mut v = FileViewer::open(&path).unwrap();
    assert_eq!(v.visible(10, 20).unwrap()[0].text, "line000");
    v.scroll_lines(-3).unwrap();
    assert_eq!(v.top(), 0);
    v.scroll_lines(5).unwrap();
    assert_eq!(v.top(), 5 * 8);
    v.scroll_lines(1000).unwrap();
    assert_eq!(v.top(), 90 * 8, "stops with the last page full");
    v.page(-1, 10).unwrap();
    assert_eq!(v.top(), 80 * 8);
    v.page(1, 10).unwrap();
    assert_eq!(v.top(), 90 * 8);
    v.visible(10, 20).unwrap();
    assert_eq!(v.position_percent(), 100);
    v.home();
    assert_eq!(v.top(), 0);
    v.end(10).unwrap();
    assert_eq!(v.top(), 90 * 8);
    v.goto_offset(8 * 42 + 5).unwrap();
    assert_eq!(v.top(), 8 * 42);
    v.goto_percent(50).unwrap();
    assert_eq!(v.top(), 8 * 50);
    v.visible(10, 20).unwrap();
    assert_eq!(v.position_percent(), 50);
    v.goto_percent(0).unwrap();
    assert_eq!(v.top(), 0);
    v.goto_offset(u64::MAX).unwrap();
    assert_eq!(v.top(), 8 * 99);
}

#[test]
fn hex_navigation_moves_in_sixteen_byte_rows() {
    let mut content = vec![0u8; 100];
    content[99] = b'z';
    let (_d, path) = file(&content);
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(2, 80).unwrap();
    v.scroll_lines(1).unwrap();
    assert_eq!(v.top(), 16);
    v.end(2).unwrap();
    assert_eq!(v.top(), 80);
    v.goto_offset(37).unwrap();
    assert_eq!(v.top(), 32);
    let rows = v.visible(10, 80).unwrap();
    assert_eq!(rows.last().unwrap().offset, 96);
}

#[test]
fn very_long_line_is_split_into_bounded_rows() {
    let mut content = vec![b'x'; 5 * LINE_CAP as usize + 123];
    content.extend_from_slice(b"\nend\n");
    let (_d, path) = file(&content);
    let mut v = FileViewer::open(&path).unwrap();
    let rows = v.visible(100, 10).unwrap();
    let offsets: Vec<u64> = rows.iter().map(|r| r.offset).collect();
    let cap = LINE_CAP;
    let end_line = 5 * cap + 124;
    assert_eq!(
        offsets,
        [0, cap, 2 * cap, 3 * cap, 4 * cap, 5 * cap, end_line]
    );
    assert_eq!(rows[0].text, "xxxxxxxxxx");
    assert_eq!(rows.last().unwrap().text, "end");
    v.end(1).unwrap();
    assert_eq!(texts(&v.visible(1, 10).unwrap()), ["end"]);
    v.scroll_lines(-1).unwrap();
    assert_eq!(v.top(), 5 * cap);
    v.goto_offset(3 * cap + 7).unwrap();
    assert_eq!(v.top(), 3 * cap);
    v.scroll_cols(i64::MAX);
    assert!(v.visible(1, 10).unwrap()[0].text.is_empty());
}

#[test]
fn reload_keeps_position_on_growth_and_clamps_on_shrink() {
    let (_d, path) = file(&hundred_lines());
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(10, 20).unwrap();
    v.goto_offset(8 * 50).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"more\n")
        .unwrap();
    v.reload().unwrap();
    assert_eq!(v.len(), 805);
    assert_eq!(v.top(), 8 * 50);
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(8 * 20)
        .unwrap();
    v.reload().unwrap();
    assert_eq!(v.len(), 160);
    assert_eq!(v.top(), 8 * 10, "clamped to the last page");
    assert_eq!(v.visible(10, 20).unwrap().last().unwrap().text, "line019");
}

#[test]
fn follow_mode_stays_at_end_while_the_file_grows() {
    let (_d, path) = file(&hundred_lines());
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(5, 20).unwrap();
    v.set_follow(true).unwrap();
    assert!(v.follow());
    assert_eq!(v.top(), 95 * 8);
    let mut f = OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(b"tail-1\ntail-2\n").unwrap();
    v.reload().unwrap();
    let rows = v.visible(5, 20).unwrap();
    assert_eq!(rows.last().unwrap().text, "tail-2");
    assert_eq!(rows.len(), 5);

    v.set_follow(false).unwrap();
    let top = v.top();
    f.write_all(b"tail-3\n").unwrap();
    v.reload().unwrap();
    assert_eq!(v.top(), top, "without follow the position is kept");
}

#[test]
fn file_that_starts_empty_picks_up_its_bom_on_reload() {
    let (_d, path) = file(b"");
    let mut v = FileViewer::open(&path).unwrap();
    fs::write(&path, utf16(true, "hi\n")).unwrap();
    v.reload().unwrap();
    assert_eq!(v.encoding(), Encoding::Utf16Le);
    assert_eq!(texts(&v.visible(5, 10).unwrap()), ["hi"]);
}

#[test]
fn opening_a_directory_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(FileViewer::open(dir.path()).is_err());
}
