//! Model-based test of `PanelState`: random sequences of navigation,
//! selection, view changes and on-disk changes followed by refreshes,
//! checked after every step against a simple reference model of what must
//! be visible, selected and under the cursor.

use farm_core::entry::PanelEntry;
use farm_core::glob::Mask;
use farm_core::panel::PanelState;
use farm_core::sort::{self, SortKey, SortMode};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

/// Names the test plays with: plain, hidden, dirs (suffix `/`), odd ones.
const POOL: &[&str] = &[
    "a.txt",
    "B.TXT",
    "c.rs",
    ".hid",
    ".hdir/",
    "dir/",
    "Dir2/",
    "日本.txt",
    "e\u{301}.md",
    "line\nbreak",
    "z10",
    "z9",
    "-dash",
    "x.txt",
];

#[derive(Debug, Clone)]
enum Op {
    Create(usize, usize),
    Remove(usize),
    Resize(usize, usize),
    Refresh,
    Move(isize),
    Home,
    End,
    PageDown(usize),
    PageUp(usize),
    Toggle,
    SelectMask(&'static str),
    DeselectMask(&'static str),
    Invert,
    SelectAll,
    Clear,
    Sort(u8, bool, bool),
    Hidden(bool),
    Filter(Option<&'static str>),
    Quick(String, bool),
    SelectName(usize),
}

fn op() -> impl Strategy<Value = Op> {
    let mask = prop_oneof![
        Just("*.txt"),
        Just("*"),
        Just("[a-c]*"),
        Just("*|*.rs"),
        Just("z*")
    ];
    prop_oneof![
        3 => (0..POOL.len(), 0..50usize).prop_map(|(i, s)| Op::Create(i, s)),
        2 => (0..POOL.len()).prop_map(Op::Remove),
        1 => (0..POOL.len(), 0..50usize).prop_map(|(i, s)| Op::Resize(i, s)),
        3 => Just(Op::Refresh),
        3 => (-5isize..6).prop_map(Op::Move),
        1 => Just(Op::Home),
        1 => Just(Op::End),
        1 => (0..6usize).prop_map(Op::PageDown),
        1 => (0..6usize).prop_map(Op::PageUp),
        3 => Just(Op::Toggle),
        1 => mask.clone().prop_map(Op::SelectMask),
        1 => mask.clone().prop_map(Op::DeselectMask),
        1 => Just(Op::Invert),
        1 => Just(Op::SelectAll),
        1 => Just(Op::Clear),
        1 => (0..5u8, any::<bool>(), any::<bool>()).prop_map(|(k, r, d)| Op::Sort(k, r, d)),
        1 => any::<bool>().prop_map(Op::Hidden),
        1 => proptest::option::of(mask).prop_map(Op::Filter),
        1 => ("[a-zA-Z.]{0,2}", any::<bool>()).prop_map(|(s, n)| Op::Quick(s, n)),
        1 => (0..POOL.len()).prop_map(Op::SelectName),
    ]
}

fn pool_name(i: usize) -> (OsString, bool) {
    let raw = POOL[i];
    match raw.strip_suffix('/') {
        Some(d) => (OsString::from(d), true),
        None => (OsString::from(raw), false),
    }
}

/// Reference model of the directory and of the panel's logical state.
#[derive(Debug, Default)]
struct Model {
    /// What the panel last read: name -> (is_dir, size).
    listed: BTreeMap<OsString, (bool, u64)>,
    selected: BTreeSet<OsString>,
    show_hidden: bool,
    filter: Option<Mask>,
}

impl Model {
    fn visible(&self, name: &OsStr) -> bool {
        let (is_dir, _) = self.listed[name];
        let hidden = name.as_encoded_bytes().first() == Some(&b'.');
        (!hidden || self.show_hidden)
            && (is_dir || self.filter.as_ref().is_none_or(|m| m.matches(name)))
    }

    fn visible_names(&self) -> BTreeSet<OsString> {
        self.listed
            .keys()
            .filter(|n| self.visible(n))
            .cloned()
            .collect()
    }

    fn prune(&mut self) {
        let visible = self.visible_names();
        self.selected.retain(|n| visible.contains(n));
    }
}

fn read_disk(dir: &Path) -> BTreeMap<OsString, (bool, u64)> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let m = fs::symlink_metadata(e.path()).unwrap();
            (e.file_name(), (m.is_dir(), m.len()))
        })
        .collect()
}

fn check(panel: &PanelState, model: &Model) -> Result<(), TestCaseError> {
    let rows: Vec<&PanelEntry> = panel.entries().collect();
    // Parent row first and only once.
    prop_assert!(rows[0].is_parent);
    prop_assert_eq!(rows.iter().filter(|e| e.is_parent).count(), 1);
    // Visible set.
    let shown: BTreeSet<OsString> = rows
        .iter()
        .filter(|e| !e.is_parent)
        .map(|e| e.file_name.clone())
        .collect();
    prop_assert_eq!(shown.len(), rows.len() - 1, "duplicate rows");
    prop_assert_eq!(&shown, &model.visible_names());
    // Order is the documented sort of these rows (read order cannot be
    // reconstructed from the rows alone).
    if panel.sort().key == SortKey::Unsorted {
        return check_selection(panel, model);
    }
    let mut resorted: Vec<PanelEntry> = rows.iter().map(|e| (*e).clone()).collect();
    sort::sort_entries(&mut resorted, panel.sort());
    let order: Vec<&OsString> = rows.iter().map(|e| &e.file_name).collect();
    let expected: Vec<&OsString> = resorted.iter().map(|e| &e.file_name).collect();
    prop_assert_eq!(order, expected);
    check_selection(panel, model)
}

fn check_selection(panel: &PanelState, model: &Model) -> Result<(), TestCaseError> {
    prop_assert!(panel.cursor() < panel.len());
    let selected: BTreeSet<OsString> = panel.selection().names().map(OsStr::to_os_string).collect();
    prop_assert_eq!(&selected, &model.selected);
    let bytes: u64 = model
        .selected
        .iter()
        .map(|n| {
            let (is_dir, size) = model.listed[n];
            if is_dir { 0 } else { size }
        })
        .sum();
    prop_assert_eq!(panel.selected_bytes(), bytes);
    prop_assert_eq!(panel.selected_count(), model.selected.len());
    let targets = panel.targets();
    if model.selected.is_empty() {
        let cur = panel.cursor_entry().unwrap();
        prop_assert_eq!(targets.len(), usize::from(!cur.is_parent));
    } else {
        let names: BTreeSet<OsString> = targets
            .iter()
            .map(|p| p.file_name().unwrap().to_os_string())
            .collect();
        prop_assert_eq!(&names, &model.selected);
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 120, ..ProptestConfig::default() })]

    #[test]
    #[cfg_attr(windows, ignore = "file name is not valid on Windows")]
    fn panel_follows_the_model(ops in proptest::collection::vec(op(), 1..60)) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut panel = PanelState::open(dir, SortMode::default()).unwrap();
        let mut model = Model { show_hidden: true, ..Model::default() };
        model.listed = read_disk(dir);
        let height = 4;
        for op in ops {
            let before = panel.cursor_entry().map(|e| e.file_name.clone());
            match &op {
                Op::Create(i, size) => {
                    let (name, is_dir) = pool_name(*i);
                    let p = dir.join(&name);
                    if fs::symlink_metadata(&p).is_err() {
                        if is_dir {
                            fs::create_dir(&p).unwrap();
                        } else {
                            fs::write(&p, vec![b'x'; *size]).unwrap();
                        }
                    }
                }
                Op::Remove(i) => {
                    let p = dir.join(pool_name(*i).0);
                    let _ = fs::remove_file(&p).or_else(|_| fs::remove_dir(&p));
                }
                Op::Resize(i, size) => {
                    let p = dir.join(pool_name(*i).0);
                    if fs::metadata(&p).is_ok_and(|m| m.is_file()) {
                        fs::write(&p, vec![b'y'; *size]).unwrap();
                    }
                }
                Op::Refresh => {
                    panel.refresh().unwrap();
                    model.listed = read_disk(dir);
                    let listed = model.listed.clone();
                    model.selected.retain(|n| listed.contains_key(n));
                    model.prune();
                    if let Some(name) = &before
                        && (name == ".." || model.visible_names().contains(name))
                    {
                        prop_assert_eq!(&panel.cursor_entry().unwrap().file_name, name);
                    }
                }
                Op::Move(d) => panel.move_cursor(*d),
                Op::Home => panel.cursor_home(),
                Op::End => panel.cursor_end(),
                Op::PageDown(h) => panel.page_down(*h),
                Op::PageUp(h) => panel.page_up(*h),
                Op::Toggle => {
                    let cur = panel.cursor_entry().unwrap().clone();
                    let at = panel.cursor();
                    panel.toggle_cursor_and_advance();
                    if !cur.is_parent && !model.selected.remove(&cur.file_name) {
                        model.selected.insert(cur.file_name.clone());
                    }
                    prop_assert_eq!(panel.cursor(), (at + 1).min(panel.len() - 1));
                }
                Op::SelectMask(m) => {
                    let mask = Mask::new(m).unwrap();
                    panel.select_mask(&mask);
                    for n in model.visible_names() {
                        if mask.matches(&n) {
                            model.selected.insert(n);
                        }
                    }
                }
                Op::DeselectMask(m) => {
                    let mask = Mask::new(m).unwrap();
                    panel.deselect_mask(&mask);
                    model.selected.retain(|n| !mask.matches(n));
                }
                Op::Invert => {
                    panel.invert_selection();
                    let all = model.visible_names();
                    model.selected = all.difference(&model.selected).cloned().collect();
                }
                Op::SelectAll => {
                    panel.select_all();
                    model.selected = model.visible_names();
                }
                Op::Clear => {
                    panel.clear_selection();
                    model.selected.clear();
                }
                Op::Sort(k, reverse, dirs_first) => {
                    let key = [SortKey::Name, SortKey::Extension, SortKey::Size, SortKey::Modified, SortKey::Unsorted][*k as usize];
                    panel.set_sort(SortMode { key, reverse: *reverse, dirs_first: *dirs_first });
                    prop_assert_eq!(panel.cursor_entry().map(|e| e.file_name.clone()), before.clone());
                }
                Op::Hidden(show) => {
                    panel.set_show_hidden(*show);
                    model.show_hidden = *show;
                    model.prune();
                }
                Op::Filter(m) => {
                    let mask = m.map(|m| Mask::new(m).unwrap());
                    panel.set_filter(mask.clone());
                    model.filter = mask;
                    model.prune();
                }
                Op::Quick(prefix, from_next) => {
                    let found = panel.quick_search(prefix, *from_next);
                    let cur = panel.cursor_entry().unwrap();
                    if found {
                        prop_assert!(!cur.is_parent);
                        prop_assert!(cur.name.to_lowercase().starts_with(&prefix.to_lowercase()));
                    } else {
                        prop_assert_eq!(Some(cur.file_name.clone()), before.clone());
                    }
                }
                Op::SelectName(i) => {
                    let name = pool_name(*i).0;
                    let found = panel.select_name(&name);
                    prop_assert_eq!(found, model.visible_names().contains(&name));
                    if found {
                        prop_assert_eq!(&panel.cursor_entry().unwrap().file_name, &name);
                    }
                }
            }
            if !matches!(op, Op::Refresh) {
                // Disk changes are invisible until a refresh.
            }
            panel.ensure_visible(height);
            prop_assert!(panel.scroll_offset <= panel.cursor());
            prop_assert!(panel.cursor() < panel.scroll_offset + height);
            check(&panel, &model)?;
        }
    }
}

#[test]
fn refresh_of_a_deleted_directory_relocates_to_the_nearest_ancestor() {
    let tmp = tempfile::tempdir().unwrap();
    let deep = tmp.path().join("a/b/c");
    fs::create_dir_all(&deep).unwrap();
    let mut panel = PanelState::open(&deep, SortMode::default()).unwrap();
    fs::remove_dir_all(tmp.path().join("a/b")).unwrap();
    let report = panel.refresh().unwrap();
    assert_eq!(
        report.relocated.as_deref(),
        Some(tmp.path().join("a").as_path())
    );
    assert_eq!(panel.cwd(), tmp.path().join("a"));
    assert!(panel.cursor_entry().unwrap().is_parent);
}

#[test]
#[cfg_attr(windows, ignore = "file name is not valid on Windows")]
fn go_parent_lands_on_the_child_even_with_odd_names() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["line\nbreak", "日本", "e\u{301}", " sp ", "..."] {
        let d = tmp.path().join(name);
        fs::create_dir(&d).unwrap();
        let mut panel = PanelState::open(&d, SortMode::default()).unwrap();
        panel.go_parent().unwrap();
        assert_eq!(panel.cursor_entry().unwrap().file_name, OsStr::new(name));
        assert_eq!(panel.prev_dir(), Some(d.as_path()));
    }
}
