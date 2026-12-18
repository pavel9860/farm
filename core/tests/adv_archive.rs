//! Adversarial ZIP listings: entry names are attacker-controlled bytes. A
//! listing must never contain empty, `.` or `..` names, names with a
//! separator, or duplicates, and must never panic, whatever the archive
//! says (zip-slip paths, absolute paths, backslashes, invalid UTF-8,
//! truncated or garbage files).

use farm_core::archive::{ArchiveEntry, list_zip_dir};
use proptest::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A stored (uncompressed) ZIP with exactly these raw entry names.
fn raw_zip(entries: &[(&[u8], &[u8])], utf8_flag: bool) -> Vec<u8> {
    raw_zip_flags(entries, if utf8_flag { 1 << 11 } else { 0 })
}

fn raw_zip_flags(entries: &[(&[u8], &[u8])], flags: u16) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let le16 = |v: u16| v.to_le_bytes();
        let le32 = |v: u32| v.to_le_bytes();
        out.extend_from_slice(&le32(0x0403_4b50));
        out.extend_from_slice(&le16(20));
        out.extend_from_slice(&le16(flags));
        out.extend_from_slice(&le16(0)); // stored
        out.extend_from_slice(&le16(0));
        out.extend_from_slice(&le16(0x21));
        out.extend_from_slice(&le32(crc));
        out.extend_from_slice(&le32(data.len() as u32));
        out.extend_from_slice(&le32(data.len() as u32));
        out.extend_from_slice(&le16(name.len() as u16));
        out.extend_from_slice(&le16(0));
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        central.extend_from_slice(&le32(0x0201_4b50));
        central.extend_from_slice(&le16(20));
        central.extend_from_slice(&le16(20));
        central.extend_from_slice(&le16(flags));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0x21));
        central.extend_from_slice(&le32(crc));
        central.extend_from_slice(&le32(data.len() as u32));
        central.extend_from_slice(&le32(data.len() as u32));
        central.extend_from_slice(&le16(name.len() as u16));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0));
        central.extend_from_slice(&le16(0));
        let attr: u32 = if name.ends_with(b"/") { 0x10 } else { 0 };
        central.extend_from_slice(&le32(attr));
        central.extend_from_slice(&le32(offset));
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn write_zip(dir: &Path, bytes: &[u8]) -> PathBuf {
    let path = dir.join("t.zip");
    fs::write(&path, bytes).unwrap();
    path
}

fn assert_sane(listing: &[ArchiveEntry]) {
    let mut seen = HashSet::new();
    for e in listing {
        assert!(!e.name.is_empty(), "empty name in {listing:?}");
        assert!(e.name != "." && e.name != "..", "dot name in {listing:?}");
        assert!(!e.name.contains('/'), "separator in {:?}", e.name);
        assert!(!e.name.contains('\\'), "backslash in {:?}", e.name);
        assert!(
            seen.insert(e.name.clone()),
            "duplicate {:?} in {listing:?}",
            e.name
        );
    }
}

fn names(listing: &[ArchiveEntry]) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = listing.iter().map(|e| (e.name.clone(), e.is_dir)).collect();
    v.sort();
    v
}

#[test]
fn hostile_names_produce_sane_listings() {
    let tmp = tempfile::tempdir().unwrap();
    let entries: Vec<(&[u8], &[u8])> = vec![
        (b"../../etc/passwd", b"root"),
        (b"/etc/shadow", b"x"),
        (b"//double/lead", b"x"),
        (b"a//b", b"x"),
        (b"./c", b"x"),
        (b"d/./e", b"x"),
        (b"dir\\sub\\win.txt", b"x"),
        (b"ok.txt", b"hello"),
        (b"ok.txt", b"duplicate"),
        (b"same", b"file"),
        (b"same/inner", b"dir"),
        (b"/", b""),
        (b"x/../y", b"x"),
    ];
    let path = write_zip(tmp.path(), &raw_zip(&entries, true));
    let root = list_zip_dir(&path, "").unwrap();
    assert_sane(&root);
    let root_names = names(&root);
    assert!(
        root_names.contains(&("ok.txt".into(), false)),
        "{root_names:?}"
    );
    assert!(root_names.contains(&("etc".into(), true)), "{root_names:?}");
    assert!(root_names.contains(&("dir".into(), true)), "{root_names:?}");
    // Every directory level is sane too, including weird spellings of it.
    for dir in [
        "etc", "/etc", "etc/", "a", "d", "dir", "dir/sub", "same", "double", "..", "../..", ".",
        "/",
    ] {
        if let Ok(listing) = list_zip_dir(&path, dir) {
            assert_sane(&listing);
        }
    }
    assert_eq!(
        names(&list_zip_dir(&path, "dir/sub").unwrap()),
        [("win.txt".into(), false)]
    );
    assert_eq!(
        names(&list_zip_dir(&path, "a").unwrap()),
        [("b".into(), false)]
    );
    assert_eq!(
        names(&list_zip_dir(&path, "/etc").unwrap()),
        names(&list_zip_dir(&path, "etc").unwrap())
    );
}

#[test]
fn invalid_utf8_names_never_panic() {
    let tmp = tempfile::tempdir().unwrap();
    for flag in [true, false] {
        let entries: Vec<(&[u8], &[u8])> = vec![
            (&[0xFF, 0xFE, b'/', b'x'], b"1"),
            (&[b'a', 0x80], b"2"),
            (&[0xC3], b"3"),
        ];
        let path = write_zip(tmp.path(), &raw_zip(&entries, flag));
        if let Ok(listing) = list_zip_dir(&path, "") {
            assert_sane(&listing);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn random_names_never_panic_or_produce_bogus_entries(
        raw in proptest::collection::vec(
            proptest::collection::vec(
                prop_oneof![Just(b'/'), Just(b'.'), Just(b'\\'), Just(b'a'), Just(b'b'), Just(0xC3u8), Just(0xA9u8), Just(0xFFu8)],
                0..10,
            ),
            1..8,
        ),
        flag in any::<bool>(),
        dir in "[/.ab]{0,5}",
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let entries: Vec<(&[u8], &[u8])> = raw.iter().map(|n| (n.as_slice(), &b"d"[..])).collect();
        let path = write_zip(tmp.path(), &raw_zip(&entries, flag));
        if let Ok(listing) = list_zip_dir(&path, &dir) {
            assert_sane(&listing);
        }
    }

    #[test]
    fn garbage_and_truncated_archives_never_panic(
        cut in 0usize..400,
        flip in proptest::collection::vec((0usize..400, any::<u8>()), 0..4),
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let entries: Vec<(&[u8], &[u8])> = vec![(b"a/b.txt", b"hello"), (b"c", b"world")];
        let mut bytes = raw_zip(&entries, true);
        for (i, b) in flip {
            let n = bytes.len();
            bytes[i % n] = b;
        }
        bytes.truncate(cut.min(bytes.len()));
        let path = write_zip(tmp.path(), &bytes);
        if let Ok(listing) = list_zip_dir(&path, "") {
            assert_sane(&listing);
        }
    }
}

#[test]
fn encrypted_entries_are_listed_without_a_password() {
    let tmp = tempfile::tempdir().unwrap();
    let entries: Vec<(&[u8], &[u8])> = vec![
        (b"secret/plans.txt", b"xxxxxxxxxxxxxxxxxx"),
        (b"readme", b"hi"),
    ];
    // General-purpose bit 0: the entry is encrypted (traditional PKWARE).
    let path = write_zip(tmp.path(), &raw_zip_flags(&entries, 1 | (1 << 11)));
    let root = list_zip_dir(&path, "").unwrap();
    assert_eq!(
        names(&root),
        [("readme".into(), false), ("secret".into(), true)]
    );
    let inner = list_zip_dir(&path, "secret").unwrap();
    assert_eq!(inner.len(), 1);
    assert_eq!(inner[0].size, 18);
}
