//! Panel navigation: directory changes (logical, normalized, relative to
//! the panel), parent-return cursor placement, Enter, cursor movement and
//! scrolling, quick search, and re-deriving rows without disk access.

use farm_core::entry::{EntryKind, PanelEntry};
use farm_core::glob::Mask;
use farm_core::panel::{EnterResult, PanelState, normalize_lexically};
use farm_core::sort::{SortKey, SortMode};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

fn cursor_name(panel: &PanelState) -> String {
    panel
        .cursor_entry()
        .map(|e| e.name.clone())
        .unwrap_or_default()
}

fn names(panel: &PanelState) -> Vec<String> {
    panel.entries().map(|e| e.name.clone()).collect()
}

/// base/{alpha/inner/, beta/, gamma/, file.txt}
fn tree() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("alpha/inner")).unwrap();
    fs::create_dir(t.path().join("beta")).unwrap();
    fs::create_dir(t.path().join("gamma")).unwrap();
    fs::write(t.path().join("file.txt"), "x").unwrap();
    t
}

#[test]
fn normalize_lexically_resolves_dots() {
    assert_eq!(
        normalize_lexically(Path::new("/a/b/../c/./d")),
        PathBuf::from("/a/c/d")
    );
    assert_eq!(
        normalize_lexically(Path::new("/a/b/..")),
        PathBuf::from("/a")
    );
    assert_eq!(normalize_lexically(Path::new("/..")), PathBuf::from("/"));
    assert_eq!(
        normalize_lexically(Path::new("a/../../b")),
        PathBuf::from("../b")
    );
}

#[test]
fn open_normalizes_its_path() {
    let t = tree();
    let panel = PanelState::open(&t.path().join("alpha/../beta/."), SortMode::default()).unwrap();
    assert_eq!(panel.cwd(), t.path().join("beta"));
}

#[test]
fn dot_dot_does_not_accumulate_in_cwd() {
    let t = tree();
    let mut panel = PanelState::open(&t.path().join("alpha/inner"), SortMode::default()).unwrap();
    panel.change_dir(Path::new("..")).unwrap();
    assert_eq!(panel.cwd(), t.path().join("alpha"));
    panel.change_dir(Path::new("..")).unwrap();
    assert_eq!(panel.cwd(), t.path());
}

#[test]
fn relative_targets_resolve_against_the_panel_not_the_process() {
    let t = tree();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.change_dir(Path::new("alpha/inner")).unwrap();
    assert_eq!(panel.cwd(), t.path().join("alpha/inner"));
}

#[test]
fn going_up_puts_the_cursor_on_the_directory_we_came_from() {
    let t = tree();
    let mut panel = PanelState::open(&t.path().join("gamma"), SortMode::default()).unwrap();
    panel.go_parent().unwrap();
    assert_eq!(panel.cwd(), t.path());
    assert_eq!(cursor_name(&panel), "gamma");

    panel.change_dir(Path::new("alpha/inner")).unwrap();
    panel.change_dir(Path::new("../..")).unwrap();
    assert_eq!(
        cursor_name(&panel),
        "alpha",
        "multi-level ascent lands on the branch we came up"
    );
}

#[test]
fn entering_the_parent_row_goes_up_with_cursor_on_origin() {
    let t = tree();
    let mut panel = PanelState::open(&t.path().join("beta"), SortMode::default()).unwrap();
    assert!(panel.cursor_entry().unwrap().is_parent);
    assert_eq!(panel.enter_cursor().unwrap(), EnterResult::ChangedDir);
    assert_eq!(panel.cwd(), t.path());
    assert_eq!(cursor_name(&panel), "beta");
}

#[test]
fn successful_change_resets_cursor_and_selection_and_records_prev_dir() {
    let t = tree();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_name(OsStr::new("file.txt"));
    panel.toggle_cursor_and_advance();
    assert_eq!(panel.selected_count(), 1);

    panel.change_dir(Path::new("beta")).unwrap();
    assert_eq!(panel.cursor(), 0);
    assert_eq!(panel.selected_count(), 0);
    assert_eq!(panel.prev_dir(), Some(t.path()));

    panel.change_dir_back().unwrap();
    assert_eq!(panel.cwd(), t.path());
    assert_eq!(panel.prev_dir(), Some(t.path().join("beta").as_path()));
}

#[test]
fn failed_change_leaves_everything_untouched() {
    let t = tree();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_name(OsStr::new("file.txt"));
    panel.toggle_cursor_and_advance();
    panel.select_name(OsStr::new("beta"));
    let before_cursor = panel.cursor();

    assert!(panel.change_dir(Path::new("does-not-exist")).is_err());
    assert!(
        panel.change_dir(Path::new("file.txt")).is_err(),
        "a file is not a directory"
    );
    assert_eq!(panel.cwd(), t.path());
    assert_eq!(panel.cursor(), before_cursor);
    assert_eq!(panel.selected_count(), 1);
    assert_eq!(panel.prev_dir(), None);
}

#[cfg(unix)]
#[test]
fn go_parent_at_root_is_a_no_op() {
    let mut panel = PanelState::open(Path::new("/"), SortMode::default()).unwrap();
    panel.go_parent().unwrap();
    assert_eq!(panel.cwd(), Path::new("/"));
}

#[cfg(unix)]
#[test]
fn symlinked_directory_can_be_entered_and_left_logically() {
    let t = tree();
    std::os::unix::fs::symlink(t.path().join("alpha"), t.path().join("beta/shortcut")).unwrap();
    let mut panel = PanelState::open(&t.path().join("beta"), SortMode::default()).unwrap();
    assert!(panel.select_name(OsStr::new("shortcut")));
    assert_eq!(panel.enter_cursor().unwrap(), EnterResult::ChangedDir);
    assert_eq!(
        panel.cwd(),
        t.path().join("beta/shortcut"),
        "cwd stays logical"
    );
    assert!(names(&panel).contains(&"inner".to_string()));

    panel.go_parent().unwrap();
    assert_eq!(
        panel.cwd(),
        t.path().join("beta"),
        "up from a link returns to where it was entered"
    );
    assert_eq!(cursor_name(&panel), "shortcut");
}

#[test]
fn entering_a_file_hands_it_back() {
    let t = tree();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_name(OsStr::new("file.txt"));
    assert_eq!(
        panel.enter_cursor().unwrap(),
        EnterResult::OpenFile(t.path().join("file.txt"))
    );
    assert_eq!(panel.cwd(), t.path());
}

#[cfg(unix)]
#[test]
fn entering_a_special_file_does_nothing() {
    let t = tempfile::tempdir().unwrap();
    let _l = std::os::unix::net::UnixListener::bind(t.path().join("sock")).unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_name(OsStr::new("sock"));
    assert_eq!(panel.enter_cursor().unwrap(), EnterResult::Nothing);
}

fn synthetic(count: usize) -> PanelState {
    let entries: Vec<PanelEntry> = (0..count)
        .map(|i| {
            let name = format!("f{i:03}");
            PanelEntry {
                name: name.clone(),
                file_name: OsString::from(&name),
                path: PathBuf::from("/v").join(&name),
                kind: EntryKind::File,
                size: i as u64,
                modified: None,
                mode: None,
                hidden: false,
                is_parent: false,
            }
        })
        .collect();
    PanelState::from_listing(PathBuf::from("/v"), entries, SortMode::default())
}

#[test]
fn cursor_moves_are_clamped() {
    let mut panel = synthetic(10);
    panel.move_cursor(-5);
    assert_eq!(panel.cursor(), 0);
    panel.move_cursor(3);
    assert_eq!(panel.cursor(), 3);
    panel.move_cursor(isize::MAX);
    assert_eq!(panel.cursor(), 9);
    panel.cursor_home();
    assert_eq!(panel.cursor(), 0);
    panel.cursor_end();
    assert_eq!(panel.cursor(), 9);

    let mut empty = synthetic(0);
    empty.move_cursor(1);
    empty.cursor_end();
    assert_eq!(empty.cursor(), 0);
    assert!(empty.cursor_entry().is_none());
}

#[test]
fn ensure_visible_keeps_cursor_inside_the_window() {
    let mut panel = synthetic(100);
    panel.set_cursor(50);
    panel.ensure_visible(10);
    assert!(panel.scroll_offset <= 50 && 50 < panel.scroll_offset + 10);
    panel.set_cursor(5);
    panel.ensure_visible(10);
    assert_eq!(panel.scroll_offset, 5);
    panel.cursor_end();
    panel.ensure_visible(10);
    assert_eq!(panel.scroll_offset, 90);
}

#[test]
fn paging_moves_cursor_and_window_by_a_page() {
    let mut panel = synthetic(100);
    panel.page_down(10);
    assert_eq!(panel.cursor(), 10);
    assert!(panel.scroll_offset <= 10 && 10 < panel.scroll_offset + 10);
    for _ in 0..20 {
        panel.page_down(10);
    }
    assert_eq!(panel.cursor(), 99);
    assert_eq!(panel.scroll_offset, 90);
    panel.page_up(10);
    assert_eq!(panel.cursor(), 89);
    assert!(panel.scroll_offset <= 89 && 89 < panel.scroll_offset + 10);
    for _ in 0..20 {
        panel.page_up(10);
    }
    assert_eq!((panel.cursor(), panel.scroll_offset), (0, 0));
}

#[test]
fn quick_search_is_case_insensitive_and_cycles() {
    let t = tempfile::tempdir().unwrap();
    for name in ["Report.txt", "readme.md", "zeta", "rust"] {
        fs::write(t.path().join(name), "").unwrap();
    }
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    assert!(panel.quick_search("RE", false));
    assert_eq!(cursor_name(&panel), "readme.md");
    assert!(panel.quick_search("re", true));
    assert_eq!(cursor_name(&panel), "Report.txt");
    assert!(panel.quick_search("re", true), "wraps around");
    assert_eq!(cursor_name(&panel), "readme.md");
    assert!(
        panel.quick_search("re", false),
        "current match is kept when not advancing"
    );
    assert_eq!(cursor_name(&panel), "readme.md");

    assert!(!panel.quick_search("nothing", false));
    assert_eq!(
        cursor_name(&panel),
        "readme.md",
        "no match leaves the cursor"
    );
    assert!(
        !panel.quick_search(".", false),
        "the parent row is not a quick-search target"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "hidden means a dot-name on Unix but a file attribute on Windows"
)]
fn settings_changes_keep_the_cursor_on_the_same_entry_without_disk_access() {
    let t = tempfile::tempdir().unwrap();
    for name in ["a.rs", "b.txt", ".hidden", "big.rs"] {
        fs::write(t.path().join(name), name.repeat(10)).unwrap();
    }
    fs::create_dir(t.path().join("subdir")).unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    assert!(panel.show_hidden(), "hidden files are shown by default");
    panel.select_name(OsStr::new("big.rs"));

    // Remove everything on disk: further changes must come from memory.
    for name in ["a.rs", "b.txt", ".hidden", "big.rs"] {
        fs::remove_file(t.path().join(name)).unwrap();
    }

    panel.set_sort(SortMode {
        reverse: true,
        ..SortMode::by(SortKey::Size)
    });
    assert_eq!(cursor_name(&panel), "big.rs");

    panel.set_show_hidden(false);
    assert!(!names(&panel).contains(&".hidden".to_string()));
    assert_eq!(cursor_name(&panel), "big.rs");
    panel.set_show_hidden(true);
    assert!(names(&panel).contains(&".hidden".to_string()));

    panel.set_filter(Some(Mask::new("*.rs").unwrap()));
    assert_eq!(
        names(&panel),
        ["..", "subdir", "big.rs", "a.rs"],
        "filter spares directories"
    );
    assert_eq!(cursor_name(&panel), "big.rs");
    assert_eq!(panel.filter().map(Mask::as_str), Some("*.rs"));

    panel.set_filter(Some(Mask::new("*.txt").unwrap()));
    assert!(
        panel.cursor() < panel.len(),
        "cursor stays in range when its entry is filtered out"
    );
    panel.set_filter(None);
    assert_eq!(panel.len(), 6);
}

#[test]
fn filter_survives_directory_changes() {
    let t = tree();
    fs::write(t.path().join("beta/keep.rs"), "").unwrap();
    fs::write(t.path().join("beta/drop.txt"), "").unwrap();
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.set_filter(Some(Mask::new("*.rs").unwrap()));
    panel.change_dir(Path::new("beta")).unwrap();
    assert_eq!(names(&panel), ["..", "keep.rs"]);
}

#[test]
fn select_name_finds_visible_rows_only() {
    let mut panel = synthetic(5);
    assert!(panel.select_name(OsStr::new("f003")));
    assert_eq!(panel.cursor(), 3);
    assert!(!panel.select_name(OsStr::new("missing")));
    assert_eq!(panel.cursor(), 3);
}
