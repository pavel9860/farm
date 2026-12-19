//! Temporary panels (panelized find results): rows named by relative path,
//! real paths as targets, refresh drops deleted paths, sort, Enter reveals
//! the real directory, leaving returns to where the panel was.

use farm_core::panel::{EnterResult, PanelState, list_entries};
use farm_core::sort::{SortKey, SortMode};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

fn tree() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for d in ["src", "src/deep", "docs"] {
        fs::create_dir_all(t.path().join(d)).unwrap();
    }
    for (f, len) in [
        ("src/main.rs", 30),
        ("src/deep/mod.rs", 10),
        ("docs/guide.md", 20),
        ("top.txt", 5),
    ] {
        fs::write(t.path().join(f), vec![b'x'; len]).unwrap();
    }
    t
}

fn names(panel: &PanelState) -> Vec<String> {
    panel.entries().map(|e| e.name.clone()).collect()
}

fn found(root: &Path) -> Vec<PathBuf> {
    [
        "src/main.rs",
        "src/deep/mod.rs",
        "docs/guide.md",
        "src/deep",
    ]
    .iter()
    .map(|p| root.join(p))
    .collect()
}

fn panelized(root: &Path) -> PanelState {
    let mut panel = PanelState::open(root, SortMode::default()).unwrap();
    panel.panelize("Find: *.rs", found(root));
    panel
}

#[test]
fn rows_are_named_by_relative_path_with_a_parent_row() {
    let t = tree();
    let panel = panelized(t.path());
    assert!(panel.is_temporary());
    assert_eq!(panel.list_title(), Some("Find: *.rs"));
    assert_eq!(panel.cwd(), t.path());
    let shown = names(&panel);
    assert_eq!(shown[0], "..");
    // Separators depend on how the test tree was joined; compare with '/'.
    let mut rest: Vec<String> = shown[1..].iter().map(|n| n.replace('\\', "/")).collect();
    rest.sort();
    let mut expected: Vec<String> = [
        "docs/guide.md",
        "src/deep",
        "src/deep/mod.rs",
        "src/main.rs",
    ]
    .map(String::from)
    .into();
    expected.sort();
    assert_eq!(rest, expected);
    let deep = panel
        .entries()
        .find(|e| e.path == t.path().join("src/deep"))
        .unwrap();
    assert!(deep.is_dir(), "directories keep their kind");
    let guide = panel
        .entries()
        .find(|e| e.path == t.path().join("docs/guide.md"))
        .unwrap();
    assert_eq!(guide.size, 20);
    assert_eq!(guide.extension(), Some("md"));
}

#[test]
fn targets_are_real_paths_of_selected_rows_or_the_cursor() {
    let t = tree();
    let mut panel = panelized(t.path());
    assert!(
        panel.targets().is_empty(),
        "cursor starts on the parent row"
    );
    panel.move_cursor(1);
    let first = panel.cursor_entry().unwrap().path.clone();
    assert_eq!(panel.targets(), vec![first.clone()]);
    assert!(first.is_absolute() && first.exists());

    panel.select_all();
    let mut targets = panel.targets();
    targets.sort();
    let mut expected = found(t.path());
    expected.sort();
    assert_eq!(targets, expected);
    assert_eq!(panel.selected_bytes(), 30 + 10 + 20);
}

#[test]
fn refresh_restats_and_drops_deleted_paths() {
    let t = tree();
    let mut panel = panelized(t.path());
    panel.select_all();
    fs::remove_file(t.path().join("src/main.rs")).unwrap();
    fs::write(t.path().join("docs/guide.md"), vec![b'y'; 99]).unwrap();
    let report = panel.refresh().unwrap();
    assert_eq!(report.removed.len(), 1);
    assert_eq!(report.modified.len(), 1);
    assert!(
        report.added.is_empty(),
        "new files in the tree are not added"
    );
    assert!(panel.is_temporary());
    assert_eq!(panel.listed_paths().unwrap().len(), 3);
    assert!(!panel.entries().any(|e| e.path.ends_with("main.rs")));
    assert_eq!(
        panel.selected_count(),
        3,
        "deleted rows leave the selection"
    );
    let guide = panel
        .entries()
        .find(|e| e.name.ends_with("guide.md"))
        .unwrap();
    assert_eq!(guide.size, 99);

    fs::write(t.path().join("src/main.rs"), "back").unwrap();
    panel.refresh().unwrap();
    assert_eq!(
        panel.listed_paths().unwrap().len(),
        3,
        "a dropped path stays dropped"
    );
}

#[test]
fn sort_orders_rows_and_keeps_the_parent_first() {
    let t = tree();
    let mut panel = panelized(t.path());
    panel.set_sort(SortMode {
        dirs_first: false,
        ..SortMode::by(SortKey::Size)
    });
    let sizes: Vec<u64> = panel.entries().skip(1).map(|e| e.size).collect();
    let mut sorted = sizes.clone();
    sorted.sort();
    assert_eq!(sizes, sorted);
    assert!(panel.entry(0).unwrap().is_parent);
    panel.set_sort(SortMode::by(SortKey::Extension));
    let first_file = panel.entries().find(|e| !e.is_dir()).unwrap();
    assert_eq!(first_file.extension(), Some("md"));
}

#[test]
fn enter_goes_to_the_real_directory_with_the_cursor_on_the_entry() {
    let t = tree();
    let mut panel = panelized(t.path());
    let target = t.path().join("src/deep/mod.rs");
    let at = panel.entries().position(|e| e.path == target).unwrap();
    panel.set_cursor(at);
    assert_eq!(panel.enter_cursor().unwrap(), EnterResult::ChangedDir);
    assert!(!panel.is_temporary());
    assert_eq!(panel.cwd(), t.path().join("src/deep"));
    assert_eq!(
        panel.cursor_entry().unwrap().file_name,
        OsStr::new("mod.rs")
    );

    // A directory row is revealed in its parent too, not entered.
    let mut panel = panelized(t.path());
    let at = panel
        .entries()
        .position(|e| e.path == t.path().join("src/deep"))
        .unwrap();
    panel.set_cursor(at);
    panel.enter_cursor().unwrap();
    assert_eq!(panel.cwd(), t.path().join("src"));
    assert_eq!(panel.cursor_entry().unwrap().name, "deep");
}

#[test]
fn leaving_returns_to_the_directory_and_previous_cursor() {
    let t = tree();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    assert!(panel.select_name(OsStr::new("top.txt")));
    panel.panelize("Find: *", found(t.path()));
    panel.move_cursor(2);
    panel.go_parent().unwrap();
    assert!(!panel.is_temporary());
    assert_eq!(panel.cwd(), t.path());
    assert_eq!(panel.cursor_entry().unwrap().name, "top.txt");
    assert_eq!(panel.prev_dir(), None, "leaving is not a directory change");

    panel.panelize("Find: *", found(t.path()));
    panel.cursor_home();
    assert!(panel.cursor_entry().unwrap().is_parent);
    panel.enter_cursor().unwrap();
    assert!(!panel.is_temporary());
    assert_eq!(panel.cursor_entry().unwrap().name, "top.txt");

    panel.panelize("Find: *", found(t.path()));
    panel.change_dir(Path::new("docs")).unwrap();
    assert!(!panel.is_temporary());
    assert_eq!(panel.cwd(), t.path().join("docs"));
}

#[test]
fn paths_outside_the_base_show_in_full_and_missing_or_duplicate_ones_are_skipped() {
    let t = tree();
    let other = tempfile::tempdir().unwrap();
    let outside = other.path().join("far.txt");
    fs::write(&outside, "far").unwrap();
    let paths = vec![
        t.path().join("top.txt"),
        t.path().join("top.txt"),
        t.path().join("missing"),
        outside.clone(),
    ];
    let (rows, kept) = list_entries(t.path(), &paths);
    assert_eq!(kept, vec![t.path().join("top.txt"), outside.clone()]);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].name, outside.display().to_string());
}

#[test]
#[cfg_attr(
    windows,
    ignore = "hidden means a dot-name on Unix but a file attribute on Windows"
)]
fn hidden_rows_follow_the_hidden_flag_by_final_component() {
    let t = tree();
    fs::write(t.path().join("src/.secret"), "s").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.panelize(
        "Find",
        vec![t.path().join("src/.secret"), t.path().join("top.txt")],
    );
    assert_eq!(panel.len(), 3);
    panel.set_show_hidden(false);
    assert_eq!(panel.len(), 2);
    assert!(!panel.entries().any(|e| e.name.ends_with(".secret")));
}
