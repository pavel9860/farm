//! The editor's text buffer: edits, undo/redo, saving, search.

use farm_core::textedit::{Encoding, TextBuffer};
use proptest::prelude::*;

fn typed(text: &str) -> TextBuffer {
    let mut b = TextBuffer::new();
    for c in text.chars() {
        if c == '\n' {
            b.insert_newline();
        } else {
            b.insert_char(c);
        }
    }
    b
}

#[test]
fn typing_and_line_ends_round_trip() {
    for text in ["a\nb\n", "a\r\nb", "", "\n\n", "tab\tand ж日😀\n"] {
        assert_eq!(TextBuffer::from_text(text).to_text(), text, "{text:?}");
    }
}

#[test]
fn backspace_and_delete_join_lines() {
    let mut b = TextBuffer::from_text("ab\ncd");
    b.move_rows(1);
    b.home();
    b.backspace();
    assert_eq!(b.to_text(), "abcd");
    assert_eq!(b.cursor(), (0, 2));
    b.delete();
    assert_eq!(b.to_text(), "abd");
    b.bottom();
    b.delete();
    b.backspace();
    assert_eq!(b.to_text(), "ab");
}

#[test]
fn newline_keeps_indentation() {
    let mut b = TextBuffer::from_text("    x");
    b.bottom();
    b.insert_newline();
    assert_eq!(b.lines(), ["    x", "    "]);
}

#[test]
fn delete_line_works_on_first_middle_last_and_only_line() {
    let mut b = TextBuffer::from_text("1\n2\n3");
    b.move_rows(1);
    b.delete_line();
    assert_eq!(b.to_text(), "1\n3");
    b.delete_line();
    assert_eq!(b.to_text(), "1");
    b.delete_line();
    assert_eq!(b.to_text(), "");
    assert_eq!(b.cursor(), (0, 0));
}

#[test]
fn undo_redo_and_modified_flag() {
    let mut b = TextBuffer::from_text("x");
    assert!(!b.is_modified());
    b.bottom();
    b.insert_char('y');
    b.insert_char('z');
    assert!(b.is_modified());
    assert!(b.undo(), "typing run is one step");
    assert_eq!(b.to_text(), "x");
    assert!(!b.is_modified(), "back at the saved state");
    assert!(b.redo());
    assert_eq!(b.to_text(), "xyz");
    assert!(b.undo());
    assert!(!b.undo(), "nothing left");
}

#[test]
fn save_is_atomic_and_keeps_line_ends_and_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    std::fs::write(&path, "a\r\nb\r\n").unwrap();
    let mut b = TextBuffer::open(&path).unwrap();
    b.bottom();
    b.insert_char('!');
    b.save(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a\r\nb!\r\n");
    assert!(!b.is_modified());
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no temp left"
    );
}

#[test]
fn non_utf8_and_binary_open_as_latin1_and_save_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("b");
    for bytes in [
        &b"a\0b\r\n\xff\xfe"[..],
        &[0xe9, b'\n'][..],
        &[0x80; 300][..],
    ] {
        std::fs::write(&p, bytes).unwrap();
        let mut b = TextBuffer::open(&p).unwrap();
        assert_eq!(b.encoding(), Encoding::Latin1);
        b.save(&p).unwrap();
        assert_eq!(
            std::fs::read(&p).unwrap(),
            bytes,
            "unchanged save is lossless"
        );
    }
    std::fs::write(&p, [0xe9]).unwrap();
    let mut b = TextBuffer::open(&p).unwrap();
    b.insert_char('日');
    assert!(b.save(&p).is_err(), "cannot encode");
    assert_eq!(
        std::fs::read(&p).unwrap(),
        [0xe9],
        "file untouched on failure"
    );
}

#[test]
fn utf8_bom_is_kept() {
    let b = TextBuffer::from_bytes(b"\xEF\xBB\xBFhi".to_vec()).unwrap();
    assert_eq!(b.to_text(), "hi");
    assert_eq!(b.to_bytes().unwrap(), b"\xEF\xBB\xBFhi");
}

#[test]
fn oversize_files_are_refused_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("big");
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(farm_core::textedit::MAX_BYTES + 1).unwrap();
    let err = TextBuffer::open(&p).unwrap_err();
    assert!(err.to_string().contains("larger than"), "{err}");
}

#[test]
fn find_selects_the_match_wraps_and_honours_case() {
    let mut b = TextBuffer::from_text("Foo bar\nbaz FOO");
    assert!(b.find_next("foo", false));
    assert_eq!(b.selection(), Some(((0, 0), (0, 3))));
    assert!(b.find_next("foo", false));
    assert_eq!(b.selection(), Some(((1, 4), (1, 7))));
    assert!(b.find_next("foo", false), "wraps to the first one");
    assert_eq!(b.selection(), Some(((0, 0), (0, 3))));
    assert!(!b.find_next("nope", false));
    assert!(b.find_next("FOO", true));
    assert_eq!(b.selection(), Some(((1, 4), (1, 7))));
    assert!(b.find_next("FOO", true), "only match: wraps onto itself");
}

#[test]
fn typing_replaces_the_selection_and_delete_removes_it() {
    let mut b = TextBuffer::from_text("hello world");
    b.select_all();
    assert_eq!(b.selected_text().as_deref(), Some("hello world"));
    b.insert_char('x');
    assert_eq!(b.to_text(), "x");
    b.select_all();
    b.backspace();
    assert_eq!(b.to_text(), "");
    assert!(b.undo() && b.undo());
    assert_eq!(b.to_text(), "hello world");
}

#[test]
fn shift_style_selection_grows_with_the_cursor_and_drops_on_plain_moves() {
    let mut b = TextBuffer::from_text("abc\ndef");
    b.set_selecting(true);
    b.right();
    b.set_selecting(true);
    b.right();
    b.set_selecting(true);
    b.move_rows(1);
    assert_eq!(b.selected_text().as_deref(), Some("abc\nde"));
    b.set_selecting(false);
    b.left();
    assert_eq!(b.selection(), None);
}

#[test]
fn cut_and_multiline_paste_round_trip() {
    let mut b = TextBuffer::from_text("one\ntwo\nthree");
    b.set_selecting(true);
    b.move_rows(1);
    let cut = b.cut().unwrap();
    assert_eq!(cut, "one\n");
    assert_eq!(b.to_text(), "two\nthree");
    b.bottom();
    b.insert_str(&cut);
    assert_eq!(b.to_text(), "two\nthreeone\n");
}

#[test]
fn replace_all_is_one_undo_step_and_counts() {
    let mut b = TextBuffer::from_text("a A a\nA");
    assert_eq!(b.replace_all("a", "bb", false), 4);
    assert_eq!(b.to_text(), "bb bb bb\nbb");
    assert_eq!(b.replace_all("zzz", "x", true), 0);
    assert!(b.undo());
    assert_eq!(b.to_text(), "a A a\nA");
    assert!(!b.undo());
    assert_eq!(b.replace_all("a", "-", true), 2, "case sensitive");
    assert_eq!(
        b.replace_all("-", "a\nb", true),
        2,
        "replacement may add lines"
    );
    assert_eq!(b.lines().len(), 4);
}

#[test]
fn replace_current_replaces_a_selected_match_then_moves_on() {
    let mut b = TextBuffer::from_text("x1 x2 x3");
    assert!(
        !b.replace_current("x", "y", true),
        "nothing selected yet: just finds"
    );
    assert!(b.replace_current("x", "y", true));
    assert!(b.replace_current("x", "y", true));
    assert_eq!(b.to_text(), "y1 y2 x3");
}

#[test]
fn dirty_rows_are_reported_once() {
    let mut b = TextBuffer::from_text("a\nb\nc");
    assert_eq!(b.take_dirty_from(), None);
    b.move_rows(2);
    b.insert_char('x');
    b.move_rows(-1);
    b.insert_char('y');
    assert_eq!(b.take_dirty_from(), Some(1));
    assert_eq!(b.take_dirty_from(), None);
    b.undo();
    assert_eq!(b.take_dirty_from(), Some(1));
}

#[derive(Debug, Clone)]
enum Op {
    Char(char),
    Newline,
    Back,
    Del,
    DelLine,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    SelectAll,
    ExtendRight,
    Cut,
    ReplaceAll,
    Find,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        proptest::sample::select(vec!['a', ' ', 'ж', '日', '😀', '\t']).prop_map(Op::Char),
        Just(Op::Newline),
        Just(Op::Back),
        Just(Op::Del),
        Just(Op::DelLine),
        Just(Op::Left),
        Just(Op::Right),
        Just(Op::Up),
        Just(Op::Down),
        Just(Op::Home),
        Just(Op::End),
        Just(Op::SelectAll),
        Just(Op::ExtendRight),
        Just(Op::Cut),
        Just(Op::ReplaceAll),
        Just(Op::Find),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    #[test]
    fn undoing_everything_restores_the_original_and_redo_the_result(
        start in "[a-z \n]{0,20}",
        ops in proptest::collection::vec(op(), 0..40),
    ) {
        let mut b = TextBuffer::from_text(&start);
        let original = b.to_text();
        for o in ops {
            match o {
                Op::Char(c) => b.insert_char(c),
                Op::Newline => b.insert_newline(),
                Op::Back => b.backspace(),
                Op::Del => b.delete(),
                Op::DelLine => b.delete_line(),
                Op::Left => b.left(),
                Op::Right => b.right(),
                Op::Up => b.move_rows(-1),
                Op::Down => b.move_rows(1),
                Op::Home => b.home(),
                Op::End => b.end(),
                Op::SelectAll => b.select_all(),
                Op::ExtendRight => {
                    b.set_selecting(true);
                    b.right();
                }
                Op::Cut => {
                    b.cut();
                }
                Op::ReplaceAll => {
                    b.replace_all("a", "ab\nc", false);
                }
                Op::Find => {
                    b.find_next("a", false);
                }
            }
            let (r, c) = b.cursor();
            prop_assert!(r < b.lines().len());
            prop_assert!(c <= b.lines()[r].chars().count());
        }
        let result = b.to_text();
        while b.undo() {}
        prop_assert_eq!(b.to_text(), original);
        while b.redo() {}
        prop_assert_eq!(b.to_text(), result);
    }
}

#[test]
fn typed_text_reads_back() {
    assert_eq!(typed("hi\nthere").to_text(), "hi\nthere");
}
