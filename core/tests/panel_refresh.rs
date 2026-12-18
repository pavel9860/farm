//! Panel refresh: change report, cursor and selection continuity, change
//! marks, and recovery when the directory disappears.

use farm_core::panel::PanelState;
use farm_core::sort::SortMode;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::time::{Duration, Instant};

fn os(names: &[&str]) -> Vec<OsString> {
    names.iter().map(OsString::from).collect()
}

fn cursor_name(panel: &PanelState) -> String {
    panel
        .cursor_entry()
        .map(|e| e.name.clone())
        .unwrap_or_default()
}

#[test]
fn reports_added_removed_and_modified_names() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("keep"), "1").unwrap();
    fs::write(t.path().join("grow"), "1").unwrap();
    fs::write(t.path().join("gone"), "1").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();

    fs::write(t.path().join("grow"), "1234").unwrap();
    fs::remove_file(t.path().join("gone")).unwrap();
    fs::write(t.path().join("new2"), "").unwrap();
    fs::write(t.path().join("new1"), "").unwrap();
    let report = panel.refresh().unwrap();

    assert_eq!(report.added, os(&["new1", "new2"]));
    assert_eq!(report.removed, os(&["gone"]));
    assert_eq!(report.modified, os(&["grow"]));
    assert_eq!(report.relocated, None);
    assert!(!report.is_empty());
    assert!(
        panel.refresh().unwrap().is_empty(),
        "nothing changed the second time"
    );
}

#[test]
fn cursor_follows_its_name_when_rows_shift() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("m"), "").unwrap();
    fs::write(t.path().join("z"), "").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_name(OsStr::new("m"));
    for name in ["a", "b", "c"] {
        fs::write(t.path().join(name), "").unwrap();
    }
    panel.refresh().unwrap();
    assert_eq!(cursor_name(&panel), "m");
}

#[test]
fn cursor_clamps_when_its_entry_disappears() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "").unwrap();
    fs::write(t.path().join("b"), "").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.cursor_end();
    assert_eq!(cursor_name(&panel), "b");
    fs::remove_file(t.path().join("b")).unwrap();
    panel.refresh().unwrap();
    assert_eq!(cursor_name(&panel), "a");
}

#[test]
fn selection_keeps_surviving_names_and_updates_sizes() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("stay"), "12").unwrap();
    fs::write(t.path().join("leave"), "123").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_all();
    assert_eq!(panel.selected_bytes(), 5);

    fs::remove_file(t.path().join("leave")).unwrap();
    fs::write(t.path().join("stay"), "1234567").unwrap();
    fs::write(t.path().join("fresh"), "").unwrap();
    panel.refresh().unwrap();

    assert_eq!(panel.selected_count(), 1);
    assert_eq!(panel.selected_bytes(), 7);
    assert_eq!(panel.targets(), vec![t.path().join("stay")]);
}

#[test]
fn added_and_modified_names_are_marked_recently_changed() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("old"), "").unwrap();
    fs::write(t.path().join("edited"), "").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    let window = Duration::from_secs(5);
    assert!(!panel.is_recently_changed(OsStr::new("old"), Instant::now(), window));

    fs::write(t.path().join("edited"), "more").unwrap();
    fs::write(t.path().join("brand-new"), "").unwrap();
    panel.refresh().unwrap();
    let now = Instant::now();
    assert!(panel.is_recently_changed(OsStr::new("brand-new"), now, window));
    assert!(panel.is_recently_changed(OsStr::new("edited"), now, window));
    assert!(!panel.is_recently_changed(OsStr::new("old"), now, window));

    let later = now + Duration::from_secs(10);
    assert!(!panel.is_recently_changed(OsStr::new("brand-new"), later, window));
    panel.prune_recently_changed(later, window);
    assert!(panel.recently_changed().is_empty());

    fs::write(t.path().join("blip"), "").unwrap();
    panel.refresh().unwrap();
    fs::remove_file(t.path().join("blip")).unwrap();
    panel.refresh().unwrap();
    assert!(
        !panel.recently_changed().contains_key(OsStr::new("blip")),
        "removed names are forgotten"
    );
}

#[test]
fn vanished_directory_moves_panel_to_nearest_existing_ancestor() {
    let t = tempfile::tempdir().unwrap();
    let deep = t.path().join("one/two/three");
    fs::create_dir_all(&deep).unwrap();
    let mut panel = PanelState::open(&deep, SortMode::default()).unwrap();

    fs::remove_dir_all(t.path().join("one/two")).unwrap();
    let report = panel.refresh().unwrap();

    assert_eq!(
        report.relocated.as_deref(),
        Some(t.path().join("one").as_path())
    );
    assert_eq!(panel.cwd(), t.path().join("one"));
    assert!(report.added.is_empty() && report.removed.is_empty());
}
