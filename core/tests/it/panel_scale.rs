//! A 100k-entry panel must stay interactive: building, re-sorting,
//! filtering and bulk selection are near-linear.
//!
//! The default tests check the results and allow a generous time that
//! only a quadratic algorithm would exceed, so they don't fail on a loaded
//! machine. The one-second budget is checked by the ignored `*_within_a_second`
//! tests: `cargo test --release --test it panel_scale -- --ignored`.

use farm_core::entry::{EntryKind, PanelEntry};
use farm_core::glob::Mask;
use farm_core::panel::PanelState;
use farm_core::sort::{SortKey, SortMode};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const COUNT: usize = 100_000;

fn listing() -> Vec<PanelEntry> {
    let mut entries = vec![PanelEntry {
        name: "..".into(),
        file_name: "..".into(),
        path: PathBuf::from("/"),
        kind: EntryKind::Dir,
        size: 0,
        modified: None,
        mode: None,
        hidden: false,
        is_parent: true,
    }];
    entries.extend((0..COUNT).map(|i| {
        // Scrambled numbering so the input is far from sorted.
        let n = (i * 7919) % COUNT;
        let name = match n % 4 {
            0 => format!("File{n}.TXT"),
            1 => format!("file{n}.rs"),
            2 => format!(".hidden{n}"),
            _ => format!("dir{n}"),
        };
        PanelEntry {
            path: PathBuf::from("/big").join(&name),
            file_name: OsString::from(&name),
            kind: if n % 4 == 3 {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            size: (n as u64 * 31) % 10_000,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n as u64)),
            mode: Some(0o644),
            hidden: name.starts_with('.'),
            is_parent: false,
            name,
        }
    }));
    entries
}

/// Generous limit for the default runs (debug builds, loaded machines).
const SLACK: Duration = Duration::from_secs(30);
/// The interactive budget, checked by the ignored tests.
const BUDGET: Duration = Duration::from_secs(1);

fn assert_within(started: Instant, limit: Duration) {
    let elapsed = started.elapsed();
    assert!(elapsed < limit, "took {elapsed:?}, limit {limit:?}");
}

#[test]
fn building_and_resorting_keeps_the_cursor() {
    building_and_resorting_keeps_the_cursor_in(SLACK);
}

#[test]
#[ignore = "wall-clock budget: run with --release -- --ignored"]
fn building_and_resorting_keeps_the_cursor_within_a_second() {
    building_and_resorting_keeps_the_cursor_in(BUDGET);
}

fn building_and_resorting_keeps_the_cursor_in(limit: Duration) {
    let entries = listing();
    let started = Instant::now();

    let mut panel = PanelState::from_listing(PathBuf::from("/big"), entries, SortMode::default());
    assert_eq!(panel.len(), COUNT + 1);
    assert_eq!(
        panel.entry(1).unwrap().name,
        "dir3",
        "dirs first, natural order"
    );

    panel.select_name(OsStr::new("file50001.rs"));
    for key in [
        SortKey::Size,
        SortKey::Modified,
        SortKey::Extension,
        SortKey::Name,
    ] {
        panel.set_sort(SortMode::by(key));
        assert_eq!(
            panel.cursor_entry().unwrap().name,
            "file50001.rs",
            "{key:?}"
        );
    }
    assert_within(started, limit);
}

#[test]
fn bulk_selection_and_targets() {
    bulk_selection_and_targets_in(SLACK);
}

#[test]
#[ignore = "wall-clock budget: run with --release -- --ignored"]
fn bulk_selection_and_targets_within_a_second() {
    bulk_selection_and_targets_in(BUDGET);
}

fn bulk_selection_and_targets_in(limit: Duration) {
    let entries = listing();
    let started = Instant::now();

    let mut panel = PanelState::from_listing(PathBuf::from("/big"), entries, SortMode::default());
    panel.select_all();
    assert_eq!(panel.selected_count(), COUNT);
    panel.invert_selection();
    assert_eq!(panel.selected_count(), 0);
    panel.select_mask(&Mask::new("*.rs").unwrap());
    assert_eq!(panel.selected_count(), COUNT / 4);
    assert_eq!(panel.targets().len(), COUNT / 4);

    assert!(panel.quick_search("file9999", true));
    for _ in 0..1000 {
        panel.toggle_cursor_and_advance();
    }
    assert_within(started, limit);
}

#[test]
fn hiding_and_filtering_with_a_large_selection() {
    hiding_and_filtering_with_a_large_selection_in(SLACK);
}

#[test]
#[ignore = "wall-clock budget: run with --release -- --ignored"]
fn hiding_and_filtering_with_a_large_selection_within_a_second() {
    hiding_and_filtering_with_a_large_selection_in(BUDGET);
}

fn hiding_and_filtering_with_a_large_selection_in(limit: Duration) {
    let entries = listing();
    let started = Instant::now();

    let mut panel = PanelState::from_listing(PathBuf::from("/big"), entries, SortMode::default());
    panel.select_all();
    panel.set_show_hidden(false);
    assert_eq!(panel.len(), COUNT / 4 * 3 + 1);
    assert_eq!(
        panel.selected_count(),
        COUNT / 4 * 3,
        "hidden entries are deselected"
    );
    panel.set_filter(Some(Mask::new("*.txt").unwrap()));
    assert_eq!(panel.len(), COUNT / 2 + 1);
    assert_eq!(
        panel.selected_count(),
        COUNT / 2,
        "filtered-out entries are deselected"
    );
    assert_within(started, limit);
}
