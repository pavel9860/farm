//! View modes: column sets, size and permission formatting, and view
//! switching being purely presentational.

use farm_core::entry::EntryKind;
use farm_core::glob::Mask;
use farm_core::panel::PanelState;
use farm_core::sort::SortMode;
use farm_core::view::{Column, ViewMode, columns_for, format_mode, format_size};
use std::ffi::OsStr;
use std::fs;

#[test]
fn column_sets_per_mode() {
    assert_eq!(columns_for(ViewMode::Brief), [Column::Name]);
    assert_eq!(columns_for(ViewMode::Wide), [Column::Name, Column::Size]);
    assert_eq!(
        columns_for(ViewMode::Full),
        [Column::Name, Column::Size, Column::Modified]
    );
    assert_eq!(
        columns_for(ViewMode::Detailed),
        [
            Column::Name,
            Column::Size,
            Column::Modified,
            Column::Permissions
        ]
    );
    for mode in [
        ViewMode::Brief,
        ViewMode::Full,
        ViewMode::Wide,
        ViewMode::Detailed,
    ] {
        assert_eq!(
            columns_for(mode)[0],
            Column::Name,
            "{mode:?} leads with the name"
        );
    }
}

#[test]
fn sizes_are_exact_below_one_kib_then_binary_units() {
    let cases: [(u64, &str); 14] = [
        (0, "0"),
        (1023, "1023"),
        (1024, "1.0K"),
        (1229, "1.2K"),
        (1536, "1.5K"),
        (10 * 1024 - 1, "10K"),
        (34 * 1024 * 1024, "34M"),
        (1023 * 1024, "1023K"),
        (1024 * 1024 - 1, "1.0M"),
        (5 * (1 << 30), "5.0G"),
        (3 << 40, "3.0T"),
        (7 << 50, "7.0P"),
        (1 << 60, "1.0E"),
        (u64::MAX, "16E"),
    ];
    for (bytes, expected) in cases {
        assert_eq!(format_size(bytes), expected, "{bytes} bytes");
    }
}

#[test]
fn size_strings_stay_narrow() {
    let mut bytes = 1u64;
    while bytes < u64::MAX / 3 {
        for b in [bytes - 1, bytes, bytes + bytes / 2] {
            assert!(format_size(b).len() <= 5, "{b} -> {}", format_size(b));
        }
        bytes *= 3;
    }
}

#[test]
fn permission_strings() {
    assert_eq!(format_mode(Some(0o755), &EntryKind::Dir), "drwxr-xr-x");
    assert_eq!(format_mode(Some(0o644), &EntryKind::File), "-rw-r--r--");
    let link = EntryKind::Symlink {
        target: None,
        target_is_dir: false,
        broken: true,
    };
    assert_eq!(format_mode(Some(0o777), &link), "lrwxrwxrwx");
    assert_eq!(format_mode(Some(0o4755), &EntryKind::File), "-rwsr-xr-x");
    assert_eq!(format_mode(Some(0o2644), &EntryKind::File), "-rw-r-Sr--");
    assert_eq!(format_mode(Some(0o1777), &EntryKind::Dir), "drwxrwxrwt");
    assert_eq!(format_mode(Some(0o1776), &EntryKind::Dir), "drwxrwxrwT");
    assert_eq!(format_mode(Some(0), &EntryKind::Other), "?---------");
    assert_eq!(format_mode(None, &EntryKind::File), "-?????????");
}

#[test]
fn switching_view_mode_keeps_cursor_and_selection() {
    let t = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        fs::write(t.path().join(name), "").unwrap();
    }
    let mut panel = PanelState::open(t.path(), SortMode::default()).unwrap();
    panel.select_mask(&Mask::new("a,c").unwrap());
    panel.select_name(OsStr::new("b"));
    for mode in [
        ViewMode::Brief,
        ViewMode::Wide,
        ViewMode::Detailed,
        ViewMode::Full,
    ] {
        panel.view_mode = mode;
        assert_eq!(panel.cursor_entry().unwrap().name, "b");
        assert_eq!(panel.selected_count(), 2);
    }
}
