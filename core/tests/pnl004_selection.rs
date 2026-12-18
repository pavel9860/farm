//! Selection: name-keyed, never the parent row, Insert semantics, masks,
//! invert/all/clear, byte totals, operation targets, and survival across
//! re-sorting and filtering.

use farm_core::glob::Mask;
use farm_core::panel::PanelState;
use farm_core::selection::Selection;
use farm_core::sort::{SortKey, SortMode};
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;

/// a.rs(1) b.rs(2) c.txt(4) sub/ in a fresh directory.
fn panel() -> (tempfile::TempDir, PanelState) {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.rs"), "1").unwrap();
    fs::write(t.path().join("b.rs"), "22").unwrap();
    fs::write(t.path().join("c.txt"), "4444").unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    let p = PanelState::open(t.path(), SortMode::default()).unwrap();
    (t, p)
}

fn selected_names(p: &PanelState) -> Vec<String> {
    p.entries()
        .filter(|e| p.is_selected(e))
        .map(|e| e.name.clone())
        .collect()
}

#[test]
fn insert_toggles_and_advances_but_never_selects_the_parent() {
    let (_t, mut p) = panel();
    assert!(p.cursor_entry().unwrap().is_parent);
    p.toggle_cursor_and_advance();
    assert_eq!(p.selected_count(), 0, "parent row is not selectable");
    assert_eq!(p.cursor(), 1);

    p.toggle_cursor_and_advance();
    assert_eq!(selected_names(&p), ["sub"]);
    assert_eq!(p.cursor(), 2);

    p.set_cursor(1);
    p.toggle_cursor_and_advance();
    assert_eq!(p.selected_count(), 0, "second Insert deselects");
}

#[test]
fn select_all_invert_and_clear_skip_the_parent() {
    let (_t, mut p) = panel();
    p.select_all();
    assert_eq!(p.selected_count(), 4);
    assert!(!p.is_selected(p.entry(0).unwrap()));

    p.select_name(OsStr::new("b.rs"));
    p.toggle_cursor_and_advance();
    p.invert_selection();
    assert_eq!(selected_names(&p), ["b.rs"]);

    p.clear_selection();
    assert_eq!(p.selected_count(), 0);
    p.invert_selection();
    assert_eq!(p.selected_count(), 4);
}

#[test]
fn selected_bytes_counts_files_only() {
    let (_t, mut p) = panel();
    p.select_all();
    assert_eq!(p.selected_bytes(), 7);
    p.deselect_mask(&Mask::new("*.txt").unwrap());
    assert_eq!(p.selected_bytes(), 3);
}

#[test]
fn mask_selection_and_deselection() {
    let (_t, mut p) = panel();
    p.select_mask(&Mask::new("*.RS").unwrap());
    assert_eq!(selected_names(&p), ["a.rs", "b.rs"]);
    p.select_mask(&Mask::new("s*").unwrap());
    assert_eq!(
        selected_names(&p),
        ["sub", "a.rs", "b.rs"],
        "directories match masks too"
    );
    p.deselect_mask(&Mask::new("a*,sub").unwrap());
    assert_eq!(selected_names(&p), ["b.rs"]);
    p.select_mask(&Mask::new("*").unwrap());
    assert_eq!(p.selected_count(), 4, "'*' never selects the parent row");
}

#[test]
fn selection_survives_resorting() {
    let (_t, mut p) = panel();
    p.select_mask(&Mask::new("a.rs,c.txt").unwrap());
    p.set_sort(SortMode {
        reverse: true,
        ..SortMode::by(SortKey::Size)
    });
    assert_eq!(selected_names(&p), ["c.txt", "a.rs"]);
    assert_eq!(p.selected_bytes(), 5);
}

#[test]
fn filtering_out_a_selected_entry_deselects_it() {
    let (_t, mut p) = panel();
    p.select_all();
    p.set_filter(Some(Mask::new("*.rs").unwrap()));
    assert_eq!(selected_names(&p), ["sub", "a.rs", "b.rs"]);
    assert_eq!(p.selected_count(), 3);
    p.set_filter(None);
    assert_eq!(
        p.selected_count(),
        3,
        "it stays deselected when shown again"
    );
}

#[test]
fn targets_are_selection_in_display_order_or_the_cursor_entry() {
    let (t, mut p) = panel();
    assert!(p.cursor_entry().unwrap().is_parent);
    assert!(p.targets().is_empty(), "the parent row is never a target");

    p.select_name(OsStr::new("c.txt"));
    assert_eq!(p.targets(), vec![t.path().join("c.txt")]);

    p.select_mask(&Mask::new("b.rs,sub").unwrap());
    let expected: Vec<PathBuf> = ["sub", "b.rs"].iter().map(|n| t.path().join(n)).collect();
    assert_eq!(p.targets(), expected, "selection wins over the cursor");
}

#[test]
fn selection_struct_tracks_names_and_bytes() {
    let mut sel = Selection::new();
    assert!(sel.is_empty());
    assert!(sel.toggle(OsStr::new("a"), 10));
    sel.insert(OsStr::new("b"), 5);
    sel.insert(OsStr::new("b"), 7);
    assert_eq!((sel.len(), sel.bytes()), (2, 17));
    assert!(!sel.toggle(OsStr::new("a"), 10));
    assert!(!sel.contains(OsStr::new("a")));
    assert!(!sel.remove(OsStr::new("a")));

    sel.insert(OsStr::new("c"), 1);
    sel.retain_present(|n| (n == "c").then_some(100));
    assert_eq!((sel.len(), sel.bytes()), (1, 100));
    assert_eq!(sel.names().collect::<Vec<_>>(), [OsStr::new("c")]);

    sel.insert(OsStr::new("huge1"), u64::MAX);
    sel.insert(OsStr::new("huge2"), u64::MAX);
    assert_eq!(sel.bytes(), u64::MAX, "saturates instead of overflowing");
    sel.remove(OsStr::new("huge1"));
    sel.remove(OsStr::new("huge2"));
    assert_eq!(sel.bytes(), 100, "and recovers exactly");
    sel.clear();
    assert_eq!((sel.len(), sel.bytes()), (0, 0));
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_names_are_selected_and_targeted_exactly() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let t = tempfile::tempdir().unwrap();
    let raw = OsString::from_vec(b"r\xe9sum\xe9.txt".to_vec());
    fs::write(t.path().join(&raw), "abc").unwrap();
    fs::write(t.path().join("other.txt"), "").unwrap();
    let mut p = PanelState::open(t.path(), SortMode::default()).unwrap();
    p.select_mask(&Mask::new("r*").unwrap());
    assert_eq!(p.selected_count(), 1);
    assert_eq!(p.selected_bytes(), 3);
    let targets = p.targets();
    assert_eq!(targets, vec![t.path().join(&raw)]);
    assert!(fs::metadata(&targets[0]).is_ok());
}
