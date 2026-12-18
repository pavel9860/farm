//! Find: content matches agree with a brute-force scan, including matches
//! straddling the 64 KiB read chunks and ASCII-only case folding next to
//! non-ASCII bytes; symlink cycles terminate.

use farm_core::find::{FindOptions, find_in_tree};
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn brute(h: &[u8], n: &[u8], cs: bool) -> bool {
    !n.is_empty()
        && h.windows(n.len()).any(|w| {
            if cs {
                w == n
            } else {
                w.eq_ignore_ascii_case(n)
            }
        })
}

fn run(root: &std::path::Path, opts: &FindOptions) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    let summary = find_in_tree(root, opts, &AtomicBool::new(false), |p| {
        assert!(out.insert(p.clone()), "reported twice: {p:?}");
    });
    assert!(summary.errors.is_empty(), "{:?}", summary.errors);
    out
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn content_search_agrees_with_brute_force(
        files in proptest::collection::vec(
            (proptest::collection::vec(prop_oneof![Just(b'a'), Just(b'B'), Just(0xC3u8), Just(0xA9u8), Just(b'\n')], 0..200),
             0usize..3),
            1..6),
        needle in proptest::collection::vec(prop_oneof![Just(b'a'), Just(b'b'), Just(0xC3u8), Just(0xA9u8)], 1..4),
        cs in any::<bool>(),
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let mut expected = BTreeSet::new();
        for (i, (body, pad)) in files.iter().enumerate() {
            // Optionally push the body across the 64 KiB chunk boundary.
            let mut data = vec![b'.'; [0, 65_536 - 2, 65_536 * 2 - 1][*pad]];
            data.extend_from_slice(body);
            let p = tmp.path().join(format!("f{i}"));
            fs::write(&p, &data).unwrap();
            if brute(&data, &needle, cs) {
                expected.insert(p);
            }
        }
        let opts = FindOptions {
            content: Some(String::from_utf8_lossy(&needle).into_owned()),
            case_sensitive: cs,
            ..FindOptions::default()
        };
        // Non-UTF-8 needles cannot be expressed as a String; only compare
        // when the needle survived the round trip.
        if opts.content.as_deref().map(str::as_bytes) == Some(&needle[..]) {
            prop_assert_eq!(run(tmp.path(), &opts), expected);
        }
    }
}

#[test]
fn straddling_matches_at_every_offset_around_the_chunk_edge() {
    let tmp = tempfile::tempdir().unwrap();
    let needle = b"Needle";
    let mut expected = BTreeSet::new();
    for shift in 0..=needle.len() + 1 {
        let mut data = vec![b'-'; 65_536 - shift];
        data.extend_from_slice(b"nEEDLE");
        data.extend_from_slice(&[b'-'; 10]);
        let p = tmp.path().join(format!("s{shift}"));
        fs::write(&p, &data).unwrap();
        expected.insert(p);
    }
    let opts = FindOptions {
        content: Some(String::from_utf8(needle.to_vec()).unwrap()),
        ..FindOptions::default()
    };
    assert_eq!(run(tmp.path(), &opts), expected);
}

#[cfg(unix)]
#[test]
fn symlink_cycles_terminate_and_each_directory_is_walked_once() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    fs::create_dir_all(a.join("b")).unwrap();
    fs::write(a.join("b/hit.txt"), b"x").unwrap();
    std::os::unix::fs::symlink(&a, a.join("b/loop")).unwrap();
    std::os::unix::fs::symlink(tmp.path(), a.join("up")).unwrap();
    let opts = FindOptions {
        name: Some(farm_core::glob::Mask::new("hit.txt").unwrap()),
        follow_symlinks: true,
        ..FindOptions::default()
    };
    let found = run(tmp.path(), &opts);
    assert_eq!(found.len(), 1, "{found:?}");
}
