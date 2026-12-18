//! Temporary panels: a panel showing a fixed list of paths (find results,
//! later a command's output) instead of a directory's entries.
//!
//! Rows are named by their path relative to the panel's directory (the
//! full path when outside it), which also keys the selection. Every
//! operation that acts on [`PanelState::targets`] gets the real paths.
//! Refreshing re-reads the metadata of the listed paths and drops those
//! that no longer exist. Leaving the list (the parent row, `go_parent`,
//! any `change_dir`) returns to a real directory.

use super::{PanelState, RefreshReport};
use crate::entry::{PanelEntry, is_hidden};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The list a temporary panel shows.
#[derive(Debug, Clone)]
pub(super) struct TempList {
    title: String,
    paths: Vec<PathBuf>,
    /// Cursor name in the directory before panelizing, restored when the
    /// list is left back to that directory.
    return_cursor: Option<OsString>,
}

/// Reads the metadata of `paths` into panel rows named relative to
/// `base`, after a parent row leading to `base` (unless it is a root).
/// Duplicates and paths that no longer exist are left out; the second
/// value is the paths that were kept, in order.
pub fn list_entries(base: &Path, paths: &[PathBuf]) -> (Vec<PanelEntry>, Vec<PathBuf>) {
    let mut seen = HashSet::new();
    let mut rows = vec![PanelEntry::parent_row(base)];
    let mut kept = Vec::with_capacity(paths.len());
    for path in paths {
        if !seen.insert(path.as_path()) {
            continue;
        }
        let metadata = fs::symlink_metadata(path);
        if metadata
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        let hidden = path
            .file_name()
            .is_some_and(|n| is_hidden(n, metadata.as_ref().ok()));
        let shown = match path.strip_prefix(base) {
            Ok(rel) if !rel.as_os_str().is_empty() => rel,
            _ => path.as_path(),
        };
        let mut entry = PanelEntry::from_metadata(
            path.clone(),
            shown.as_os_str().to_os_string(),
            metadata,
            None,
        );
        entry.hidden = hidden;
        rows.push(entry);
        kept.push(path.clone());
    }
    (rows, kept)
}

impl PanelState {
    /// Turns the panel into a temporary panel over `paths`, titled
    /// `title`. The current directory stays the base for relative names
    /// and is where leaving the list returns to, with the cursor back on
    /// the row it was on. Panelizing a temporary panel replaces its list
    /// but keeps that return point. Reads the metadata of every path.
    pub fn panelize(&mut self, title: impl Into<String>, paths: Vec<PathBuf>) {
        let return_cursor = match &self.list {
            Some(list) => list.return_cursor.clone(),
            None => self.cursor_entry().map(|e| e.file_name.clone()),
        };
        let (rows, kept) = list_entries(&self.cwd, &paths);
        self.list = Some(TempList {
            title: title.into(),
            paths: kept,
            return_cursor,
        });
        self.install_listing(rows);
    }

    /// Whether this is a temporary panel.
    pub fn is_temporary(&self) -> bool {
        self.list.is_some()
    }

    /// The temporary panel's title.
    pub fn list_title(&self) -> Option<&str> {
        self.list.as_ref().map(|l| l.title.as_str())
    }

    /// The paths a temporary panel lists (deleted ones already dropped).
    pub fn listed_paths(&self) -> Option<&[PathBuf]> {
        self.list.as_ref().map(|l| l.paths.as_slice())
    }

    /// Re-reads the listed paths, permanently dropping those that are
    /// gone.
    pub(super) fn refresh_list(&mut self) -> Option<RefreshReport> {
        let list = self.list.as_mut()?;
        let (rows, kept) = list_entries(&self.cwd, &list.paths);
        list.paths = kept;
        Some(self.apply_refresh(rows))
    }

    /// After a `change_dir` that replaced a temporary panel: when it went
    /// back to the base directory, the cursor returns to where it was
    /// before panelizing. Returns whether that happened.
    pub(super) fn finish_leaving(&mut self, list: Option<TempList>, old_cwd: &Path) -> bool {
        match list {
            Some(list) if self.cwd == old_cwd => {
                if let Some(name) = list.return_cursor {
                    self.select_name(&name);
                }
                true
            }
            _ => false,
        }
    }

    /// Enter on a temporary panel row: goes to the directory holding it,
    /// cursor on it.
    pub(super) fn reveal_entry(&mut self, path: &Path) -> io::Result<()> {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(());
        };
        self.change_dir(dir)?;
        self.select_name(name);
        Ok(())
    }
}
