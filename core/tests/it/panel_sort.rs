//! Sort ordering: natural case-insensitive names, every key, reverse,
//! directories-first, the pinned parent row, and determinism.

use farm_core::entry::{EntryKind, PanelEntry};
use farm_core::sort::{SortKey, SortMode, natural_cmp, sort_entries};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

fn file(name: &str, size: u64, age_secs: u64) -> PanelEntry {
    PanelEntry {
        name: name.to_owned(),
        file_name: OsString::from(name),
        path: PathBuf::from("/d").join(name),
        kind: EntryKind::File,
        size,
        modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age_secs)),
        mode: None,
        hidden: false,
        is_parent: false,
    }
}

fn dir(name: &str) -> PanelEntry {
    PanelEntry {
        kind: EntryKind::Dir,
        size: 4096,
        ..file(name, 0, 0)
    }
}

fn parent() -> PanelEntry {
    PanelEntry {
        name: "..".into(),
        file_name: "..".into(),
        path: PathBuf::from("/"),
        is_parent: true,
        ..dir("..")
    }
}

fn names(entries: &[PanelEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

fn sorted(mut entries: Vec<PanelEntry>, mode: SortMode) -> Vec<PanelEntry> {
    sort_entries(&mut entries, mode);
    entries
}

#[test]
fn natural_order_compares_digit_runs_numerically() {
    assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
    assert_eq!(natural_cmp("file10", "file9"), Ordering::Greater);
    assert_eq!(natural_cmp("a1b2", "a1b10"), Ordering::Less);
    assert_eq!(natural_cmp("x", "x1"), Ordering::Less);
    assert_eq!(
        natural_cmp("v007", "v7"),
        Ordering::Equal,
        "leading zeros ignored"
    );
    assert_eq!(
        natural_cmp("n99999999999999999999999", "n100000000000000000000000"),
        Ordering::Less,
        "numbers longer than u64 still compare"
    );
}

#[test]
fn name_sort_is_natural_and_case_insensitive() {
    let input = vec![
        file("file10", 0, 0),
        file("File2", 0, 0),
        file("file1", 0, 0),
        file("apple", 0, 0),
    ];
    let out = sorted(input, SortMode::default());
    assert_eq!(names(&out), ["apple", "file1", "File2", "file10"]);
}

#[test]
fn ties_are_broken_by_exact_name_regardless_of_input_order() {
    let a = sorted(vec![file("a", 0, 0), file("A", 0, 0)], SortMode::default());
    let b = sorted(vec![file("A", 0, 0), file("a", 0, 0)], SortMode::default());
    assert_eq!(names(&a), names(&b));
    assert_eq!(names(&a), ["A", "a"]);
}

#[test]
fn parent_row_stays_first_under_every_mode() {
    for key in [
        SortKey::Name,
        SortKey::Extension,
        SortKey::Size,
        SortKey::Modified,
        SortKey::Unsorted,
    ] {
        for reverse in [false, true] {
            for dirs_first in [false, true] {
                let input = vec![file("zz", 9, 1), dir("aa"), parent(), file("00", 0, 9)];
                let out = sorted(
                    input,
                    SortMode {
                        key,
                        reverse,
                        dirs_first,
                    },
                );
                assert!(
                    out[0].is_parent,
                    "{key:?} reverse={reverse} dirs_first={dirs_first}"
                );
            }
        }
    }
}

#[test]
fn directories_first_even_when_reversed() {
    let input = vec![
        file("b.txt", 0, 0),
        dir("zdir"),
        file("a.txt", 0, 0),
        dir("adir"),
    ];
    let fwd = sorted(input.clone(), SortMode::default());
    assert_eq!(names(&fwd), ["adir", "zdir", "a.txt", "b.txt"]);
    let rev = sorted(
        input,
        SortMode {
            reverse: true,
            ..SortMode::default()
        },
    );
    assert_eq!(names(&rev), ["zdir", "adir", "b.txt", "a.txt"]);
}

#[test]
fn symlinks_to_directories_group_with_directories() {
    let mut link = file("link", 0, 0);
    link.kind = EntryKind::Symlink {
        target: None,
        target_is_dir: true,
        broken: false,
    };
    let out = sorted(
        vec![file("a.txt", 0, 0), link, dir("zdir")],
        SortMode::default(),
    );
    assert_eq!(names(&out), ["link", "zdir", "a.txt"]);
}

#[test]
fn without_dirs_first_directories_mix_with_files() {
    let input = vec![file("b", 0, 0), dir("c"), file("a", 0, 0)];
    let out = sorted(
        input,
        SortMode {
            dirs_first: false,
            ..SortMode::default()
        },
    );
    assert_eq!(names(&out), ["a", "b", "c"]);
}

#[test]
fn size_sort_ascending_with_name_tiebreak() {
    let input = vec![
        file("big", 300, 0),
        file("b", 100, 0),
        file("small", 1, 0),
        file("a", 100, 0),
    ];
    let out = sorted(input.clone(), SortMode::by(SortKey::Size));
    assert_eq!(names(&out), ["small", "a", "b", "big"]);
    let rev = sorted(
        input,
        SortMode {
            reverse: true,
            ..SortMode::by(SortKey::Size)
        },
    );
    assert_eq!(names(&rev), ["big", "a", "b", "small"]);
}

#[test]
fn modified_sort_oldest_first_unknown_first() {
    let mut unknown = file("unknown", 0, 0);
    unknown.modified = None;
    let input = vec![
        file("new", 0, 1),
        unknown,
        file("old", 0, 500),
        file("mid", 0, 50),
    ];
    let out = sorted(input, SortMode::by(SortKey::Modified));
    assert_eq!(names(&out), ["unknown", "old", "mid", "new"]);
}

#[test]
fn extension_sort_groups_by_extension_then_name() {
    let input = vec![
        file("b.txt", 0, 0),
        file("a.rs", 0, 0),
        file("Makefile", 0, 0),
        file("a.TXT", 0, 0),
        file("c.rs", 0, 0),
    ];
    let out = sorted(input, SortMode::by(SortKey::Extension));
    assert_eq!(names(&out), ["Makefile", "a.rs", "c.rs", "a.TXT", "b.txt"]);
}

#[test]
fn unsorted_keeps_read_order_with_dirs_first() {
    let input = vec![
        parent(),
        file("z", 0, 0),
        dir("y"),
        file("a", 0, 0),
        dir("b"),
    ];
    let out = sorted(input, SortMode::by(SortKey::Unsorted));
    assert_eq!(names(&out), ["..", "y", "b", "z", "a"]);
}

#[test]
fn result_does_not_depend_on_input_order() {
    let base: Vec<PanelEntry> = (0..50)
        .map(|i| {
            file(
                &format!("f{}", (i * 37) % 50),
                (i % 7) as u64,
                (i % 5) as u64,
            )
        })
        .collect();
    for key in [
        SortKey::Name,
        SortKey::Extension,
        SortKey::Size,
        SortKey::Modified,
    ] {
        let mode = SortMode::by(key);
        let mut reversed = base.clone();
        reversed.reverse();
        assert_eq!(
            names(&sorted(base.clone(), mode)),
            names(&sorted(reversed, mode)),
            "{key:?}"
        );
    }
}
