//! Adversarial tests for the line-based state formats: any path survives
//! escaping, and an escaped path never spans lines or fields.
#![cfg(unix)]

use farm_core::frecency::Frecency;
use farm_core::state::{escape_path, unescape_path};
use proptest::prelude::*;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

proptest! {
    #[test]
    fn any_path_round_trips(bytes in prop::collection::vec(any::<u8>().prop_filter("no NUL", |b| *b != 0), 0..64)) {
        let path = PathBuf::from(OsString::from_vec(bytes));
        let text = escape_path(&path).unwrap();
        prop_assert!(!text.contains(['\n', '\r', '\t']));
        prop_assert_eq!(unescape_path(&text), Some(path));
    }

    #[test]
    fn frecency_text_round_trips(names in prop::collection::vec(prop::collection::vec(1u8..=255, 1..16), 1..8)) {
        let mut db = Frecency::new();
        let mut paths = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            let mut bytes = b"/".to_vec();
            bytes.extend(name);
            let path = PathBuf::from(OsString::from_vec(bytes));
            db.visit(&path, 1_000 + i as u64);
            paths.push(path);
        }
        let (back, skipped) = Frecency::from_text(&db.to_text());
        prop_assert_eq!(skipped, 0);
        for p in &paths {
            prop_assert!(back.score(p, 2_000).is_some(), "{:?} lost", p);
        }
    }
}
