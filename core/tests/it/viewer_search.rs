//! VWR-002: streaming viewer search with wraparound.

use farm_core::viewer::{Direction, FileViewer, SEARCH_CHUNK, SearchHit, SearchQuery};
use proptest::prelude::*;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

fn file(content: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, content).unwrap();
    (dir, path)
}

fn text(q: &str) -> SearchQuery {
    SearchQuery {
        text: q.to_string(),
        case_sensitive: true,
        ..SearchQuery::default()
    }
}

fn find(v: &mut FileViewer, q: &SearchQuery, dir: Direction) -> Option<SearchHit> {
    v.search(q, dir, &AtomicBool::new(false)).unwrap()
}

fn hit(offset: u64, len: usize, wrapped: bool) -> Option<SearchHit> {
    Some(SearchHit {
        offset,
        len,
        wrapped,
    })
}

const FRUIT: &[u8] = b"apple\nbanana\ncherry\napple pie\nend\n";

#[test]
fn forward_search_steps_through_matches_then_wraps_to_the_first() {
    let (_d, path) = file(FRUIT);
    let mut v = FileViewer::open(&path).unwrap();
    let q = text("apple");
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(0, 5, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(20, 5, false));
    // No match after offset 20: only the wrap pass over [0, 21) can find 0.
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(0, 5, true));
}

#[test]
fn backward_search_wraps_past_the_start_to_the_last_match() {
    let (_d, path) = file(FRUIT);
    let mut v = FileViewer::open(&path).unwrap();
    // From the top (offset 0) nothing precedes; "end" at 30 is only reachable
    // by wrapping to the end of the file.
    assert_eq!(
        find(&mut v, &text("end"), Direction::Backward),
        hit(30, 3, true)
    );

    v.clear_match();
    v.goto_offset(32).unwrap();
    let q = text("apple");
    assert_eq!(find(&mut v, &q, Direction::Backward), hit(20, 5, false));
    assert_eq!(find(&mut v, &q, Direction::Backward), hit(0, 5, false));
    assert_eq!(find(&mut v, &q, Direction::Backward), hit(20, 5, true));
}

#[test]
fn single_match_is_found_again_through_the_wrap() {
    let (_d, path) = file(b"xx needle xx");
    let mut v = FileViewer::open(&path).unwrap();
    let q = text("needle");
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(3, 6, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(3, 6, true));
    assert_eq!(find(&mut v, &q, Direction::Backward), hit(3, 6, true));
}

#[test]
fn no_match_and_empty_query_return_none_and_keep_position() {
    let (_d, path) = file(FRUIT);
    let mut v = FileViewer::open(&path).unwrap();
    v.goto_offset(13).unwrap();
    assert_eq!(find(&mut v, &text("zzz"), Direction::Forward), None);
    assert_eq!(find(&mut v, &text(""), Direction::Backward), None);
    assert_eq!(v.top(), 13);
    assert_eq!(v.current_match(), None);
}

#[test]
fn hit_scrolls_into_view_and_is_highlighted() {
    let content: String = (0..200).map(|i| format!("row {i}\n")).collect();
    let (_d, path) = file(content.as_bytes());
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(10, 40).unwrap();
    let h = find(&mut v, &text("row 150"), Direction::Forward).unwrap();
    assert_eq!(v.current_match(), Some((h.offset, 7)));
    let rows = v.visible(10, 40).unwrap();
    let row = rows.iter().find(|r| r.highlight.is_some()).unwrap();
    assert_eq!(row.offset, h.offset);
    assert_eq!(&row.text[row.highlight.clone().unwrap()], "row 150");
    // A match already on screen does not move the view.
    let top = v.top();
    find(&mut v, &text("row 152"), Direction::Forward).unwrap();
    assert_eq!(v.top(), top);
}

#[test]
fn hit_far_to_the_right_scrolls_horizontally() {
    let mut line = vec![b'.'; 500];
    line.extend_from_slice(b"TARGET\n");
    let (_d, path) = file(&line);
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(5, 40).unwrap();
    find(&mut v, &text("TARGET"), Direction::Forward).unwrap();
    assert!(v.left_col() > 400);
    let rows = v.visible(5, 40).unwrap();
    let hl = rows[0].highlight.clone().unwrap();
    assert_eq!(&rows[0].text[hl], "TARGET");
}

#[test]
fn case_insensitive_folds_ascii_only() {
    let (_d, path) = file("ÉCOLE École Ecole ecole".as_bytes());
    let mut v = FileViewer::open(&path).unwrap();
    let q = SearchQuery {
        text: "ecole".into(),
        ..SearchQuery::default()
    };
    // "Ecole" (14) and "ecole" (20); "ÉCOLE"/"École" differ in a non-ASCII letter.
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(14, 5, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(20, 5, false));
    v.clear_match();
    let q = SearchQuery {
        text: "ÉCOLE".into(),
        ..SearchQuery::default()
    };
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(0, 6, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(7, 6, false));
    let q = SearchQuery {
        text: "éCOLE".into(),
        ..SearchQuery::default()
    };
    assert_eq!(find(&mut v, &q, Direction::Forward), None);
}

#[test]
fn whole_words_rejects_matches_inside_words() {
    let (_d, path) = file("cat concat cat_x cats, (cat) écat".as_bytes());
    let mut v = FileViewer::open(&path).unwrap();
    let q = SearchQuery {
        text: "cat".into(),
        case_sensitive: true,
        whole_words: true,
        hex_bytes: None,
    };
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(0, 3, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(24, 3, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(0, 3, true));
}

#[test]
fn hex_query_matches_raw_bytes() {
    let (_d, path) = file(b"\x00\x01\xDE\xAD\xBE\xEF\x00\xDE\xAD");
    let mut v = FileViewer::open(&path).unwrap();
    let q = SearchQuery {
        hex_bytes: Some(vec![0xDE, 0xAD]),
        ..SearchQuery::default()
    };
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(2, 2, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(7, 2, false));
    // Bytes 7 and 8 sit either side of the gap after the eighth pair.
    let rows = v.visible(2, 80).unwrap();
    assert_eq!(&rows[0].text[rows[0].highlight.clone().unwrap()], "DE  AD");
}

#[test]
fn utf16_search_matches_code_units_not_bytes() {
    let mut bytes = vec![0xFF, 0xFE];
    for u in "Ab 中b\nab".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let (_d, path) = file(&bytes);
    let mut v = FileViewer::open(&path).unwrap();
    let q = SearchQuery {
        text: "ab".into(),
        ..SearchQuery::default()
    };
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(2, 4, false));
    assert_eq!(find(&mut v, &q, Direction::Forward), hit(14, 4, false));
    assert_eq!(
        find(&mut v, &text("中b"), Direction::Backward),
        hit(8, 4, false)
    );
}

#[test]
fn match_spanning_a_chunk_boundary_is_found_both_ways() {
    let chunk = SEARCH_CHUNK as usize;
    let mut content = vec![b'x'; 2 * chunk + 100];
    let first = chunk - 3;
    content[first..first + 6].copy_from_slice(b"NEEDLE");
    let len = content.len() as u64;
    // Backward windows are aligned to the end of the candidate range
    // (len - 6 + 1), so this one straddles the boundary of the last window.
    let second = (len - 5 - SEARCH_CHUNK - 3) as usize;
    content[second..second + 6].copy_from_slice(b"NEEDLE");
    let (_d, path) = file(&content);
    let mut v = FileViewer::open(&path).unwrap();
    let q = text("NEEDLE");
    assert_eq!(
        find(&mut v, &q, Direction::Forward),
        hit(first as u64, 6, false)
    );
    v.clear_match();
    v.home();
    assert_eq!(
        find(&mut v, &q, Direction::Backward),
        hit(second as u64, 6, true)
    );
}

#[test]
fn cancelled_search_reports_interrupted() {
    let (_d, path) = file(FRUIT);
    let mut v = FileViewer::open(&path).unwrap();
    let err = v
        .search(&text("apple"), Direction::Forward, &AtomicBool::new(true))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Interrupted);
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Brute-force model of the documented search semantics for ASCII content.
fn model(
    hay: &[u8],
    q: &SearchQuery,
    start: u64,
    current: Option<u64>,
    dir: Direction,
) -> Option<(u64, bool)> {
    let n = q.text.len();
    let eq = |a: u8, b: u8| {
        if q.case_sensitive {
            a == b
        } else {
            a.eq_ignore_ascii_case(&b)
        }
    };
    let all: Vec<u64> = (0..=hay.len().saturating_sub(n))
        .filter(|&p| p + n <= hay.len())
        .filter(|&p| {
            hay[p..p + n]
                .iter()
                .zip(q.text.bytes())
                .all(|(&a, b)| eq(a, b))
        })
        .filter(|&p| {
            !q.whole_words
                || ((p == 0 || !is_word(hay[p - 1])) && hay.get(p + n).is_none_or(|&b| !is_word(b)))
        })
        .map(|p| p as u64)
        .collect();
    match dir {
        Direction::Forward => {
            let s = current.map_or(start, |m| m + 1);
            all.iter()
                .find(|&&p| p >= s)
                .map(|&p| (p, false))
                .or(all.first().map(|&p| (p, true)))
        }
        Direction::Backward => {
            let e = current.unwrap_or(start);
            all.iter()
                .rev()
                .find(|&&p| p < e)
                .map(|&p| (p, false))
                .or(all.last().map(|&p| (p, true)))
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Every search terminates and agrees with the brute-force model,
    /// including whole-words, case folding, wraparound and repeated searches.
    #[test]
    fn search_matches_brute_force_model(
        hay in proptest::collection::vec(prop_oneof![Just(b'a'), Just(b'A'), Just(b'b'), Just(b'_'), Just(b' '), Just(b'\n')], 0..200),
        needle in "[aAb_ ]{1,3}",
        case_sensitive: bool,
        whole_words: bool,
        start in 0u64..200,
        dirs in proptest::collection::vec(any::<bool>(), 1..5),
    ) {
        let (_d, path) = file(&hay);
        let mut v = FileViewer::open(&path).unwrap();
        v.goto_offset(start).unwrap();
        let top = v.top();
        let q = SearchQuery { text: needle, case_sensitive, whole_words, hex_bytes: None };
        let mut current = None;
        for forward in dirs {
            let dir = if forward { Direction::Forward } else { Direction::Backward };
            let got = find(&mut v, &q, dir).map(|h| (h.offset, h.wrapped));
            let want = model(&hay, &q, top, current, dir);
            prop_assert_eq!(got, want);
            if let Some((off, _)) = got {
                current = Some(off);
            }
        }
    }

    /// Whole-word search over arbitrary bytes (invalid UTF-8 included) always
    /// terminates, and any hit really is the needle.
    #[test]
    fn whole_word_search_terminates_on_arbitrary_bytes(
        hay in proptest::collection::vec(any::<u8>(), 0..300),
        needle in proptest::collection::vec(any::<u8>(), 1..4),
        forward: bool,
    ) {
        let (_d, path) = file(&hay);
        let mut v = FileViewer::open(&path).unwrap();
        let q = SearchQuery {
            text: String::from_utf8_lossy(&needle).into_owned(),
            case_sensitive: false,
            whole_words: true,
            hex_bytes: None,
        };
        let dir = if forward { Direction::Forward } else { Direction::Backward };
        for _ in 0..3 {
            if let Some(h) = find(&mut v, &q, dir) {
                let got = &hay[h.offset as usize..h.offset as usize + h.len];
                prop_assert!(got.eq_ignore_ascii_case(q.text.as_bytes()));
            }
        }
    }
}
