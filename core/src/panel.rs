//! One panel: current directory, its listing, cursor, scroll position,
//! sort/filter settings and selection.
//!
//! The full directory listing is kept in read order; the visible rows are
//! a sorted, filtered index over it, so changing sort, hidden-file
//! visibility or the filter never touches the disk. Selection is keyed by
//! file name (see [`Selection`]) and only ever contains visible,
//! non-parent rows.

use crate::entry::{self, PanelEntry};
use crate::glob::Mask;
use crate::selection::Selection;
use crate::sort::{self, SortKeys, SortMode};
use crate::view::ViewMode;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

mod archive;
mod list;
mod refresh;
mod remote;
mod select;

pub use list::list_entries;
pub use refresh::RefreshReport;

/// Outcome of [`PanelState::enter_cursor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnterResult {
    /// The panel moved into a directory (or to the parent).
    ChangedDir,
    /// The cursor is on a non-directory; the caller decides how to open it.
    OpenFile(PathBuf),
    /// Nothing to do: empty panel or a special file (FIFO, socket, device).
    Nothing,
}

/// State of one file panel.
#[derive(Debug, Clone)]
pub struct PanelState {
    cwd: PathBuf,
    /// Listing in directory read order, parent row included.
    raw: Vec<PanelEntry>,
    /// Sort keys for `raw`, recomputed whenever `raw` is replaced.
    keys: SortKeys,
    /// Indices into `raw` of the visible rows, in display order.
    view: Vec<usize>,
    cursor: usize,
    /// First visible row; maintained by [`PanelState::ensure_visible`] and
    /// the paging methods.
    pub scroll_offset: usize,
    sort: SortMode,
    /// Display mode; purely presentational.
    pub view_mode: ViewMode,
    show_hidden: bool,
    filter: Option<Mask>,
    prev_dir: Option<PathBuf>,
    selection: Selection,
    recently_changed: HashMap<OsString, Instant>,
    /// Set while this is a temporary panel (see [`PanelState::panelize`]).
    list: Option<list::TempList>,
    /// Open archives, outermost first (see [`PanelState::open_archive`]).
    frames: Vec<archive::Frame>,
}

/// Makes `path` canonical-looking without touching the filesystem: drops
/// `.` components and resolves `..` against the preceding component, the
/// way a shell's logical `cd` does. `..` at the root stays at the root;
/// leading `..` of a relative path are kept.
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::ParentDir | Component::CurDir) | None => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}

/// The first component of `descendant` below `ancestor`, if `descendant`
/// lies strictly inside it.
fn child_toward(ancestor: &Path, descendant: &Path) -> Option<OsString> {
    match descendant
        .strip_prefix(ancestor)
        .ok()?
        .components()
        .next()?
    {
        Component::Normal(name) => Some(name.to_os_string()),
        _ => None,
    }
}

fn is_visible(entry: &PanelEntry, show_hidden: bool, filter: Option<&Mask>) -> bool {
    if entry.is_parent {
        return true;
    }
    if entry.hidden && !show_hidden {
        return false;
    }
    entry.is_dir() || filter.is_none_or(|mask| mask.matches(&entry.file_name))
}

/// Bytes an entry contributes to the selection total; directories count
/// as zero because their metadata size says nothing about their contents.
fn selectable_size(entry: &PanelEntry) -> u64 {
    if entry.is_dir() { 0 } else { entry.size }
}

impl PanelState {
    /// Opens a panel on `dir`. A relative `dir` is resolved against the
    /// process working directory; the result is lexically normalized.
    /// Hidden files are shown by default.
    pub fn open(dir: &Path, sort: SortMode) -> io::Result<Self> {
        let cwd = normalize_lexically(&std::path::absolute(dir)?);
        let raw = entry::read_directory(&cwd)?;
        Ok(Self::from_listing(cwd, raw, sort))
    }

    /// Builds a panel over an already-read listing without touching the
    /// disk. `cwd` should be absolute and normalized; `entries` is taken
    /// as the directory's read order.
    pub fn from_listing(cwd: PathBuf, entries: Vec<PanelEntry>, sort: SortMode) -> Self {
        let mut panel = PanelState {
            cwd,
            raw: Vec::new(),
            keys: SortKeys::default(),
            view: Vec::new(),
            cursor: 0,
            scroll_offset: 0,
            sort,
            view_mode: ViewMode::default(),
            show_hidden: true,
            filter: None,
            prev_dir: None,
            selection: Selection::new(),
            recently_changed: HashMap::new(),
            list: None,
            frames: Vec::new(),
        };
        panel.install_listing(entries);
        panel
    }

    /// The current directory: absolute, lexically normalized, logical
    /// (symlinks are not resolved).
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The directory the panel was in before the last successful
    /// [`change_dir`](Self::change_dir).
    pub fn prev_dir(&self) -> Option<&Path> {
        self.prev_dir.as_deref()
    }

    /// Visible rows in display order.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &PanelEntry> + DoubleEndedIterator {
        self.view.iter().map(move |&i| &self.raw[i])
    }

    /// The visible row at `index`.
    pub fn entry(&self, index: usize) -> Option<&PanelEntry> {
        self.view.get(index).map(|&i| &self.raw[i])
    }

    /// Number of visible rows.
    pub fn len(&self) -> usize {
        self.view.len()
    }

    /// Whether there are no visible rows.
    pub fn is_empty(&self) -> bool {
        self.view.is_empty()
    }

    /// Cursor position as an index into the visible rows.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The row under the cursor.
    pub fn cursor_entry(&self) -> Option<&PanelEntry> {
        self.entry(self.cursor)
    }

    /// Current sort mode.
    pub fn sort(&self) -> SortMode {
        self.sort
    }

    /// Whether hidden entries are listed.
    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// The active file filter, if any.
    pub fn filter(&self) -> Option<&Mask> {
        self.filter.as_ref()
    }

    /// The current selection.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Changes directory. Relative targets resolve against the panel's
    /// cwd and the result is normalized lexically, so `..` leaves a
    /// symlinked directory the way it was entered. On failure nothing
    /// changes. On success the selection is cleared, `prev_dir` is set and
    /// the cursor goes to the first row, except when moving to an ancestor:
    /// then it lands on the entry leading back to where we came from.
    /// Changing to the current directory just refreshes it, except that
    /// a temporary panel always becomes a directory listing again.
    pub fn change_dir(&mut self, target: &Path) -> io::Result<()> {
        let dest = self.clamp_remote(normalize_lexically(&self.cwd.join(target)));
        if dest == self.cwd && self.list.is_none() {
            return self.refresh().map(drop);
        }
        let (raw, depth) = match self.archive_target(&dest)? {
            archive::Target::Inside { depth, rows } => (rows, depth),
            archive::Target::Outside => (entry::read_directory(&dest)?, 0),
        };
        self.switch_to(dest, raw, depth);
        Ok(())
    }

    /// The directory [`PanelState::change_dir`] would read for `target`
    /// when that is a plain local read that can run off-thread; `None`
    /// for archives, hosts, temporary panels and the current directory.
    pub fn plan_local_change(&self, target: &Path) -> Option<PathBuf> {
        if !self.is_plain_local() {
            return None;
        }
        let dest = normalize_lexically(&self.cwd.join(target));
        (dest != self.cwd).then_some(dest)
    }

    /// Finishes a change planned by [`PanelState::plan_local_change`] with
    /// the listing read meanwhile. False (nothing changes) when the panel
    /// is no longer a plain local one.
    pub fn commit_local_change(&mut self, dest: PathBuf, raw: Vec<PanelEntry>) -> bool {
        if !self.is_plain_local() {
            return false;
        }
        self.switch_to(dest, raw, 0);
        true
    }

    fn switch_to(&mut self, dest: PathBuf, raw: Vec<PanelEntry>, depth: usize) {
        let left_archive = self.is_virtual() && depth == 0;
        self.keep_frames(depth);
        let old = std::mem::replace(&mut self.cwd, dest);
        let list = self.list.take();
        self.install_listing(raw);
        if let Some(child) = child_toward(&self.cwd, &old) {
            self.select_name(&child);
        }
        if !self.finish_leaving(list, &old) && !left_archive {
            self.prev_dir = Some(old);
        }
    }

    /// Goes to the parent directory; does nothing at a filesystem root or
    /// at the root of an SFTP host.
    /// A temporary panel goes back to its directory instead.
    pub fn go_parent(&mut self) -> io::Result<()> {
        if self.list.is_some() {
            return self.change_dir(&self.cwd.clone());
        }
        if self.is_remote_root() {
            return Ok(());
        }
        match self.cwd.parent().map(Path::to_path_buf) {
            Some(parent) => self.change_dir(&parent),
            None => Ok(()),
        }
    }

    /// Returns to [`prev_dir`](Self::prev_dir) (`cd -`); does nothing if
    /// there is none.
    pub fn change_dir_back(&mut self) -> io::Result<()> {
        match self.prev_dir.clone() {
            Some(prev) => self.change_dir(&prev),
            None => Ok(()),
        }
    }

    /// Acts on the cursor row (Enter): the parent row goes up, anything
    /// enterable (including a symlink to a directory) is entered, other
    /// files and symlinks are handed back to the caller to open. In a
    /// temporary panel every row is revealed instead: the panel goes to
    /// the directory holding it, with the cursor on it.
    pub fn enter_cursor(&mut self) -> io::Result<EnterResult> {
        let Some(entry) = self.cursor_entry() else {
            return Ok(EnterResult::Nothing);
        };
        if entry.is_parent {
            self.go_parent()?;
            return Ok(EnterResult::ChangedDir);
        }
        if self.list.is_some() {
            let path = entry.path.clone();
            self.reveal_entry(&path)?;
            return Ok(EnterResult::ChangedDir);
        }
        if entry.is_dir() {
            let name = PathBuf::from(&entry.file_name);
            self.change_dir(&name)?;
            return Ok(EnterResult::ChangedDir);
        }
        Ok(match entry.kind {
            entry::EntryKind::Other => EnterResult::Nothing,
            _ => EnterResult::OpenFile(entry.path.clone()),
        })
    }

    /// Whether `name` was added or modified by a refresh less than
    /// `window` before `now`.
    pub fn is_recently_changed(&self, name: &OsStr, now: Instant, window: Duration) -> bool {
        self.recently_changed
            .get(name)
            .is_some_and(|&at| now.saturating_duration_since(at) < window)
    }

    /// Forgets change marks older than `window`.
    pub fn prune_recently_changed(&mut self, now: Instant, window: Duration) {
        self.recently_changed
            .retain(|_, at| now.saturating_duration_since(*at) < window);
    }

    /// Change marks recorded by [`refresh`](Self::refresh), by file name.
    pub fn recently_changed(&self) -> &HashMap<OsString, Instant> {
        &self.recently_changed
    }

    /// Moves the cursor by `delta` rows, clamped to the listing.
    pub fn move_cursor(&mut self, delta: isize) {
        let Some(last) = self.view.len().checked_sub(1) else {
            self.cursor = 0;
            return;
        };
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    /// Puts the cursor on row `index`, clamped to the listing.
    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = index.min(self.view.len().saturating_sub(1));
    }

    /// Cursor to the first row.
    pub fn cursor_home(&mut self) {
        self.cursor = 0;
    }

    /// Cursor to the last row.
    pub fn cursor_end(&mut self) {
        self.cursor = self.view.len().saturating_sub(1);
    }

    /// Moves the cursor and the scroll position down one page of `height`
    /// rows.
    pub fn page_down(&mut self, height: usize) {
        let height = height.max(1);
        self.set_cursor(self.cursor.saturating_add(height));
        let max_offset = self.view.len().saturating_sub(height);
        self.scroll_offset = self.scroll_offset.saturating_add(height).min(max_offset);
        self.ensure_visible(height);
    }

    /// Moves the cursor and the scroll position up one page of `height`
    /// rows.
    pub fn page_up(&mut self, height: usize) {
        let height = height.max(1);
        self.cursor = self.cursor.saturating_sub(height);
        self.scroll_offset = self.scroll_offset.saturating_sub(height);
        self.ensure_visible(height);
    }

    /// Adjusts `scroll_offset` so the cursor lies in
    /// `[scroll_offset, scroll_offset + height)` and no rows are wasted
    /// below the end of the listing.
    pub fn ensure_visible(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        if self.cursor < self.scroll_offset {
            self.scroll_offset = self.cursor;
        } else if self.cursor >= self.scroll_offset.saturating_add(height) {
            self.scroll_offset = self.cursor + 1 - height;
        }
        self.scroll_offset = self
            .scroll_offset
            .min(self.view.len().saturating_sub(height));
    }

    /// Puts the cursor on the visible row named `name`; returns whether
    /// such a row exists. `".."` names the parent row.
    pub fn select_name(&mut self, name: &OsStr) -> bool {
        match self
            .view
            .iter()
            .position(|&i| self.raw[i].file_name == name)
        {
            Some(pos) => {
                self.cursor = pos;
                true
            }
            None => false,
        }
    }

    /// Moves the cursor to the next row whose display name starts with
    /// `prefix`, ignoring case, searching from the cursor (or the row
    /// after it when `from_next`) and wrapping around. Returns whether a
    /// match was found; the cursor stays put otherwise.
    pub fn quick_search(&mut self, prefix: &str, from_next: bool) -> bool {
        let len = self.view.len();
        let needle: Vec<char> = prefix.chars().flat_map(char::to_lowercase).collect();
        let start = if from_next {
            self.cursor + 1
        } else {
            self.cursor
        };
        for step in 0..len {
            let pos = (start + step) % len;
            let entry = &self.raw[self.view[pos]];
            let mut name = entry.name.chars().flat_map(char::to_lowercase);
            if !entry.is_parent && needle.iter().all(|&c| name.next() == Some(c)) {
                self.cursor = pos;
                return true;
            }
        }
        false
    }

    /// Changes the sort mode, keeping the cursor on the same entry.
    pub fn set_sort(&mut self, sort: SortMode) {
        self.sort = sort;
        self.rederive();
    }

    /// Shows or hides hidden entries, keeping the cursor on the same entry
    /// when it stays visible. Newly hidden entries are deselected.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
        self.rederive();
    }

    /// Sets the file filter. It applies to non-directories only, so the
    /// tree stays navigable, and survives directory changes. Entries it
    /// hides are deselected.
    pub fn set_filter(&mut self, filter: Option<Mask>) {
        self.filter = filter;
        self.rederive();
    }

    /// Replaces the listing wholesale (new directory): resets cursor,
    /// scroll, selection and change marks.
    fn install_listing(&mut self, raw: Vec<PanelEntry>) {
        self.set_raw(raw);
        self.selection.clear();
        self.recently_changed.clear();
        self.cursor = 0;
        self.scroll_offset = 0;
        self.rebuild_view();
    }

    /// Recomputes visible rows, keeping the cursor on the same name.
    fn rederive(&mut self) {
        let name = self.cursor_entry().map(|e| e.file_name.clone());
        let previous = self.cursor;
        self.rebuild_view();
        self.restore_cursor(name.as_deref(), previous);
    }

    fn restore_cursor(&mut self, name: Option<&OsStr>, fallback: usize) {
        if !name.is_some_and(|n| self.select_name(n)) {
            self.set_cursor(fallback);
        }
        self.scroll_offset = self.scroll_offset.min(self.cursor);
    }

    fn set_raw(&mut self, raw: Vec<PanelEntry>) {
        self.keys = SortKeys::new(&raw);
        self.raw = raw;
    }

    /// Recomputes the visible rows from `raw` and deselects every entry
    /// that is no longer visible. Selected names absent from `raw`
    /// altogether must be removed by the caller.
    fn rebuild_view(&mut self) {
        let filter = self.filter.as_ref();
        let show_hidden = self.show_hidden;
        let mut visible = vec![false; self.raw.len()];
        let mut view = Vec::with_capacity(self.raw.len());
        for (i, entry) in self.raw.iter().enumerate() {
            if is_visible(entry, show_hidden, filter) {
                visible[i] = true;
                view.push(i);
            }
        }
        sort::sort_indices_with_keys(&self.raw, &self.keys, &mut view, self.sort);
        self.view = view;
        if self.selection.is_empty() {
            return;
        }
        for (entry, &shown) in self.raw.iter().zip(&visible) {
            if !shown {
                self.selection.remove(&entry.file_name);
            }
        }
    }
}
