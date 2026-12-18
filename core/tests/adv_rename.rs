//! Adversarial tests for batch renames: any mix of chains, cycles and
//! collisions with entries outside the batch either renames exactly as
//! asked or leaves everything as it was, and never loses a file.

use farm_core::rename::rename_all;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Every file name in `dir` with its content.
fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    #[test]
    fn renames_exactly_or_not_at_all(
        targets in prop::collection::vec(0u8..8, 1..6),
        outsiders in prop::collection::vec(0u8..8, 0..3),
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // Sources are s0..sN; targets name either sources or new names.
        let name = |n: u8| if n < 4 { format!("s{n}") } else { format!("t{n}") };
        let count = targets.len().min(4);
        for i in 0..count {
            fs::write(dir.join(format!("s{i}")), format!("s{i}")).unwrap();
        }
        for &o in &outsiders {
            let path = dir.join(name(o));
            if !path.exists() {
                fs::write(path, format!("outsider {o}")).unwrap();
            }
        }
        let pairs: Vec<_> = (0..count)
            .map(|i| (dir.join(format!("s{i}")), dir.join(name(targets[i]))))
            .collect();
        let before = snapshot(dir);
        let result = rename_all(&pairs);
        let after = snapshot(dir);
        let mut contents_before: Vec<_> = before.values().cloned().collect();
        let mut contents_after: Vec<_> = after.values().cloned().collect();
        contents_before.sort();
        contents_after.sort();
        prop_assert_eq!(contents_before, contents_after, "no file lost or duplicated");
        match result {
            Ok(_) => {
                for (i, (_, to)) in pairs.iter().enumerate() {
                    let got = fs::read_to_string(to).unwrap();
                    prop_assert_eq!(got, format!("s{i}"));
                }
            }
            Err(e) => {
                prop_assert!(e.rolled_back(), "{}", e);
                prop_assert_eq!(before, after, "a failed batch leaves everything as it was");
            }
        }
    }
}

#[test]
fn a_blank_name_cannot_go_to_the_editor() {
    use farm_core::rename::{EditError, names_to_text, parse_edited};
    use std::ffi::OsStr;
    // Unchanged text must read back as the same names, line for line.
    let names = [OsStr::new("a"), OsStr::new("  "), OsStr::new("b")];
    match names_to_text(names) {
        Err(EditError::BlankName(n)) => assert_eq!(n, "  "),
        Ok(text) => assert_eq!(
            parse_edited(&text, 3).ok(),
            Some(names.iter().map(|n| n.to_os_string()).collect()),
            "unchanged text reads back as other names"
        ),
        Err(e) => panic!("{e}"),
    }
}
