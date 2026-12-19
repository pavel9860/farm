//! Adversarial tests for the streaming viewer: row navigation must agree in
//! both directions and with a one-shot render, on random bytes (CRLF,
//! invalid UTF-8, tabs, wide characters, over-long lines); search must agree
//! with a brute-force reference, including ASCII case folding next to
//! non-ASCII bytes and whole-word checks against Unicode word characters.

use farm_core::viewer::{Direction, FileViewer, LINE_CAP, SearchQuery, ViewMode};
use proptest::prelude::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

fn file(content: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, content).unwrap();
    (dir, path)
}

/// Byte soup that stresses row geometry and decoding.
fn soup() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        4 => "[a-z ]{1,12}".prop_map(String::into_bytes),
        2 => Just(b"\n".to_vec()),
        2 => Just(b"\r\n".to_vec()),
        1 => Just(b"\r".to_vec()),
        1 => Just(b"\t".to_vec()),
        1 => Just("é".as_bytes().to_vec()),
        1 => Just("日本".as_bytes().to_vec()),
        1 => Just("😀".as_bytes().to_vec()),
        1 => Just("e\u{301}".as_bytes().to_vec()),
        1 => Just(vec![0xFF]),
        1 => Just(vec![0xC3]),
        1 => Just(vec![0x80, 0x80]),
        1 => Just(vec![0xE6, 0x97]),
        1 => Just(vec![0x1B, b'[', b'2', b'J']),
    ];
    proptest::collection::vec(piece, 0..120).prop_map(|v| v.concat())
}

/// Offsets and texts of every screen row, rendered in one call from home.
fn full_render(v: &mut FileViewer, width: u16) -> Vec<(u64, String)> {
    v.home();
    v.visible(u16::MAX, width)
        .unwrap()
        .into_iter()
        .map(|r| (r.offset, r.text))
        .collect()
}

/// Scrolls one row at a time to the end and back, checking every step
/// against the one-shot render.
fn check_scrolling(v: &mut FileViewer, width: u16) -> Result<(), TestCaseError> {
    let all = full_render(v, width);
    let row = |v: &mut FileViewer| {
        v.visible(1, width)
            .unwrap()
            .into_iter()
            .next()
            .map(|r| (r.offset, r.text))
    };
    v.home();
    if all.is_empty() {
        prop_assert_eq!(row(v), None);
        return Ok(());
    }
    // Down one row at a time, then once more past the end.
    for (k, expected) in all.iter().enumerate() {
        prop_assert_eq!(row(v), Some(expected.clone()), "scrolling down, row {}", k);
        v.scroll_lines(1).unwrap();
    }
    prop_assert_eq!(row(v), all.last().cloned(), "scrolled past the end");
    // And back up, then once more past the start.
    for (k, expected) in all.iter().enumerate().rev() {
        prop_assert_eq!(row(v), Some(expected.clone()), "scrolling up, row {}", k);
        v.scroll_lines(-1).unwrap();
    }
    prop_assert_eq!(row(v), all.first().cloned(), "scrolled past the start");

    // end() shows exactly the last rows.
    for h in [1u16, 3, 7] {
        v.end(h).unwrap();
        let rows: Vec<(u64, String)> = v
            .visible(h, width)
            .unwrap()
            .into_iter()
            .map(|r| (r.offset, r.text))
            .collect();
        let start = all.len().saturating_sub(h as usize);
        prop_assert_eq!(&rows[..], &all[start..], "end({}) mismatch", h);
    }

    // goto_offset lands on the row containing the offset.
    {
        for (i, &(off, _)) in all.iter().enumerate() {
            let next = all.get(i + 1).map_or(u64::MAX, |r| r.0);
            for target in [off, (off + next.min(v.len())) / 2] {
                if target >= next || target >= v.len() {
                    continue;
                }
                v.goto_offset(target).unwrap();
                let row = v.visible(1, width).unwrap()[0].offset;
                prop_assert_eq!(row, off, "goto_offset({}) landed on row {}", target, row);
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

    #[test]
    fn rows_agree_in_every_direction(
        bytes in soup(),
        width in prop_oneof![Just(1u16), Just(2), Just(5), Just(80)],
        mode in 0..3u8,
    ) {
        let (_d, path) = file(&bytes);
        let mut v = FileViewer::open(&path).unwrap();
        let mode = match mode {
            0 => ViewMode::Text { wrap: false },
            1 => ViewMode::Text { wrap: true },
            _ => ViewMode::Hex,
        };
        v.set_mode(mode).unwrap();
        check_scrolling(&mut v, width)?;
    }
}

#[test]
fn rows_agree_across_soft_breaks_of_a_huge_line() {
    // One line of 3.5 * LINE_CAP bytes mixing multi-byte characters, so soft
    // breaks have to move back onto character boundaries, then a CRLF tail.
    let mut bytes = Vec::new();
    let unit = "ab日😀é\t".as_bytes();
    while (bytes.len() as u64) < LINE_CAP * 7 / 2 {
        bytes.extend_from_slice(unit);
    }
    bytes.extend_from_slice(b"\r\nlast\r\n");
    let (_d, path) = file(&bytes);
    let mut v = FileViewer::open(&path).unwrap();
    // Unwrapped only: wrapped rows of 64 KiB at width 80 would be thousands
    // of screen rows per logical row, which the proptest covers in small.
    let all = full_render(&mut v, 80);
    assert_eq!(
        all.len(),
        5,
        "{:?}",
        all.iter().map(|r| r.0).collect::<Vec<_>>()
    );
    for (i, (off, text)) in all.iter().enumerate() {
        assert!(std::str::from_utf8(&bytes[*off as usize..]).is_ok() || i > 0);
        assert!(!text.contains('\u{FFFD}'), "row {i} split a character");
    }
    check_scrolling(&mut v, 80).unwrap();
}

/// ASCII-only folding, as documented.
fn fold(b: u8) -> u8 {
    b.to_ascii_lowercase()
}

/// The character whose UTF-8 encoding ends exactly at `p`, if any.
fn char_ending_at(h: &[u8], p: usize) -> Option<char> {
    (1..=4.min(p)).find_map(|k| {
        let s = std::str::from_utf8(&h[p - k..p]).ok()?;
        let mut it = s.chars();
        let c = it.next()?;
        it.next().is_none().then_some(c)
    })
}

/// The character whose UTF-8 encoding starts exactly at `p`, if any.
fn char_starting_at(h: &[u8], p: usize) -> Option<char> {
    (1..=4).find_map(|k| {
        let s = std::str::from_utf8(h.get(p..p + k)?).ok()?;
        let mut it = s.chars();
        let c = it.next()?;
        it.next().is_none().then_some(c)
    })
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn brute(h: &[u8], n: &[u8], case_sensitive: bool, whole: bool) -> Vec<u64> {
    if n.is_empty() || n.len() > h.len() {
        return Vec::new();
    }
    (0..=h.len() - n.len())
        .filter(|&p| {
            let eq = (0..n.len()).all(|k| {
                if case_sensitive {
                    h[p + k] == n[k]
                } else {
                    fold(h[p + k]) == fold(n[k])
                }
            });
            eq && (!whole
                || (!char_ending_at(h, p).is_some_and(word)
                    && !char_starting_at(h, p + n.len()).is_some_and(word)))
        })
        .map(|p| p as u64)
        .collect()
}

fn search_all(path: &std::path::Path, q: &SearchQuery, dir: Direction) -> (Vec<u64>, Option<u64>) {
    let mut v = FileViewer::open(path).unwrap();
    v.set_mode(ViewMode::Text { wrap: false }).unwrap();
    let cancel = AtomicBool::new(false);
    let mut hits = Vec::new();
    loop {
        match v.search(q, dir, &cancel).unwrap() {
            None => return (hits, None),
            Some(hit) if hit.wrapped => {
                // The first backward search wraps immediately from the top.
                if dir == Direction::Backward && hits.is_empty() {
                    hits.push(hit.offset);
                    continue;
                }
                return (hits, Some(hit.offset));
            }
            Some(hit) => {
                assert!(hits.len() < 100_000, "search does not terminate");
                hits.push(hit.offset);
            }
        }
    }
}

fn hay() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        Just(b"a".to_vec()),
        Just(b"A".to_vec()),
        Just(b"b".to_vec()),
        Just(b"B".to_vec()),
        Just(b"_".to_vec()),
        Just(b"1".to_vec()),
        Just(b" ".to_vec()),
        Just(b"\n".to_vec()),
        Just(b"-".to_vec()),
        Just("é".as_bytes().to_vec()),
        Just("É".as_bytes().to_vec()),
        Just("ß".as_bytes().to_vec()),
        Just("日".as_bytes().to_vec()),
        Just("\u{a0}".as_bytes().to_vec()),
        Just(vec![0xFF]),
        Just(vec![0xC3]),
        Just(vec![0x89]),
    ];
    proptest::collection::vec(piece, 0..200).prop_map(|v| v.concat())
}

fn needle() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just("a"),
            Just("A"),
            Just("b"),
            Just("_"),
            Just(" "),
            Just("é"),
            Just("É"),
            Just("日"),
        ],
        1..4,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn search_agrees_with_brute_force(
        h in hay(),
        n in needle(),
        case_sensitive in any::<bool>(),
        whole_words in any::<bool>(),
    ) {
        let (_d, path) = file(&h);
        let q = SearchQuery {
            text: n.clone(),
            case_sensitive,
            whole_words,
            hex_bytes: None,
        };
        let expected = brute(&h, n.as_bytes(), case_sensitive, whole_words);
        let (fwd, wrapped) = search_all(&path, &q, Direction::Forward);
        prop_assert_eq!(&fwd, &expected, "forward");
        prop_assert_eq!(wrapped, expected.first().copied(), "forward wrap");
        let (mut back, _) = search_all(&path, &q, Direction::Backward);
        back.reverse();
        prop_assert_eq!(&back, &expected, "backward");
    }

    #[test]
    fn hex_search_agrees_with_brute_force(
        h in proptest::collection::vec(prop_oneof![Just(0u8), Just(1), Just(0xFF), Just(b'a')], 0..300),
        n in proptest::collection::vec(prop_oneof![Just(0u8), Just(1), Just(0xFF), Just(b'a')], 1..4),
    ) {
        let (_d, path) = file(&h);
        let q = SearchQuery { hex_bytes: Some(n.clone()), ..SearchQuery::default() };
        let expected = brute(&h, &n, true, false);
        let (fwd, wrapped) = search_all(&path, &q, Direction::Forward);
        prop_assert_eq!(&fwd, &expected);
        prop_assert_eq!(wrapped, expected.first().copied());
    }
}

#[test]
fn search_finds_matches_straddling_window_edges() {
    use farm_core::viewer::SEARCH_CHUNK;
    let chunk = SEARCH_CHUNK as usize;
    let mut h = vec![b'.'; 3 * chunk + 10];
    let needle = b"needle";
    let spots = [0, chunk - 3, 2 * chunk - 1, 3 * chunk + 4];
    for &s in &spots {
        h[s..s + needle.len()].copy_from_slice(needle);
    }
    // A whole-word neighbour exactly at a window edge.
    let (_d, path) = file(&h);
    for whole in [false, true] {
        let q = SearchQuery {
            text: "NEEDLE".into(),
            case_sensitive: false,
            whole_words: whole,
            hex_bytes: None,
        };
        let (fwd, wrapped) = search_all(&path, &q, Direction::Forward);
        assert_eq!(fwd, spots.iter().map(|&s| s as u64).collect::<Vec<_>>());
        assert_eq!(wrapped, Some(0));
        let (mut back, _) = search_all(&path, &q, Direction::Backward);
        back.reverse();
        assert_eq!(back, fwd);
    }
}

#[test]
fn degenerate_files_never_panic() {
    let cases: Vec<Vec<u8>> = vec![
        vec![],
        vec![0xEF, 0xBB, 0xBF],
        vec![0xFF, 0xFE],
        vec![0xFF, 0xFE, b'a'],
        vec![0xFE, 0xFF, 0xD8, 0x3D],
        vec![0xFF, 0xFE, 0x00, 0xDC, 0x0A, 0x00],
        b"\n".to_vec(),
        b"\r\n".to_vec(),
        b"\r".to_vec(),
        vec![0],
        vec![b'\n'; 10_000],
        vec![0xC3; 5000],
    ];
    let cancel = AtomicBool::new(false);
    for bytes in cases {
        let (_d, path) = file(&bytes);
        let mut v = FileViewer::open(&path).unwrap();
        for mode in [
            ViewMode::Text { wrap: false },
            ViewMode::Text { wrap: true },
            ViewMode::Hex,
        ] {
            v.set_mode(mode).unwrap();
            for (h, w) in [(0, 0), (1, 1), (5, 3), (24, 80)] {
                v.visible(h, w).unwrap();
                v.end(h).unwrap();
                v.visible(h, w).unwrap();
                v.page(-3, h).unwrap();
                v.page(3, h).unwrap();
                v.scroll_lines(-1).unwrap();
                v.scroll_lines(1).unwrap();
                v.scroll_cols(i64::MAX);
                v.scroll_cols(i64::MIN);
                for p in [0, 1, 50, 99, 100, 255] {
                    v.goto_percent(p).unwrap();
                    v.visible(h, w).unwrap();
                }
                v.goto_offset(u64::MAX).unwrap();
                v.visible(h, w).unwrap();
                let _ = v.position_percent();
            }
            for q in ["a", "\n", "\u{FFFD}", "日"] {
                for dir in [Direction::Forward, Direction::Backward] {
                    let query = SearchQuery {
                        text: q.into(),
                        case_sensitive: false,
                        whole_words: true,
                        hex_bytes: None,
                    };
                    v.search(&query, dir, &cancel).unwrap();
                }
            }
            v.reload().unwrap();
            v.set_follow(true).unwrap();
            v.reload().unwrap();
        }
    }
}

#[test]
fn reload_after_truncate_and_growth_stays_consistent() {
    let (_d, path) = file(&b"line\n".repeat(1000));
    let mut v = FileViewer::open(&path).unwrap();
    v.visible(10, 40).unwrap();
    v.end(10).unwrap();
    fs::write(&path, b"x").unwrap();
    v.reload().unwrap();
    let rows = v.visible(10, 40).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].text, "x");
    fs::write(&path, "\u{feff}é\r\n".repeat(3)).unwrap();
    v.reload().unwrap();
    v.home();
    let rows = v.visible(10, 40).unwrap();
    assert_eq!(rows[0].text, "é");
    // Shrinking without reload must not panic or loop.
    fs::write(&path, b"").unwrap();
    v.visible(10, 40).unwrap();
    v.end(10).unwrap();
    v.page(1, 10).unwrap();
}

/// Throughput of a search that scans a whole 1 GiB file (the needle is only
/// at the very end). Run with `cargo test --release -- --ignored`.
#[test]
#[ignore = "writes and scans a 1 GiB file; run manually in release"]
fn search_throughput_1gib() {
    use std::io::Write;
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.txt");
    let size: usize = 1 << 30;
    {
        let line = b"the quick brown fox jumps over the lazy dog 0123456789 THE QUICK\n";
        let mut block = Vec::with_capacity(1 << 20);
        while block.len() + line.len() <= 1 << 20 {
            block.extend_from_slice(line);
        }
        let mut f = std::io::BufWriter::new(fs::File::create(&path).unwrap());
        let mut written = 0;
        while written + block.len() <= size - 16 {
            f.write_all(&block).unwrap();
            written += block.len();
        }
        f.write_all(b"\nzebra-needle\n").unwrap();
    }
    let len = fs::metadata(&path).unwrap().len();
    let cancel = AtomicBool::new(false);
    for (label, case_sensitive, whole_words) in [
        ("case-sensitive", true, false),
        ("case-insensitive", false, false),
        ("whole-word", true, true),
    ] {
        let mut v = FileViewer::open(&path).unwrap();
        let q = SearchQuery {
            text: "zebra-needle".into(),
            case_sensitive,
            whole_words,
            hex_bytes: None,
        };
        let started = Instant::now();
        let hit = v.search(&q, Direction::Forward, &cancel).unwrap().unwrap();
        let secs = started.elapsed().as_secs_f64();
        assert_eq!(hit.offset, len - 13);
        eprintln!("{label}: {:.0} MB/s ({secs:.2} s)", len as f64 / secs / 1e6);
    }
}

#[test]
fn display_width_follows_east_asian_width_and_combining_classes() {
    use farm_core::viewer::display_width;
    let cases = [
        ('a', 1),
        ('中', 2),
        ('\u{3000}', 2), // ideographic space
        ('\u{FF61}', 1), // halfwidth ideographic full stop
        ('🚀', 2),       // U+1F680, East_Asian_Width=W
        ('✅', 2),       // U+2705, East_Asian_Width=W
        ('☔', 2),       // U+2614, East_Asian_Width=W
        ('🀄', 2),       // U+1F004, East_Asian_Width=W
        ('\u{094D}', 0), // Devanagari virama, a nonspacing mark
        ('\u{05C7}', 0), // Hebrew qamats qatan, a nonspacing mark
        ('\u{200D}', 0), // zero width joiner
        ('\u{0301}', 0),
        ('é', 1),
        ('\u{2400}', 1), // the control pictures the viewer maps controls to
        ('\u{FFFD}', 1),
    ];
    for (c, w) in cases {
        assert_eq!(display_width(c), w, "U+{:04X}", u32::from(c));
    }
}
