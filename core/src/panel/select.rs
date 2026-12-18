//! Selection operations on a panel. Only visible, non-parent rows are
//! ever selected.

use super::{PanelState, selectable_size};
use crate::entry::PanelEntry;
use crate::glob::Mask;
use std::path::PathBuf;

impl PanelState {
    /// Whether `entry` is selected. The parent row never is.
    pub fn is_selected(&self, entry: &PanelEntry) -> bool {
        !entry.is_parent && self.selection.contains(&entry.file_name)
    }

    /// Toggles selection of the cursor row (unless it is the parent row)
    /// and moves the cursor down one row, like Far's Insert key.
    pub fn toggle_cursor_and_advance(&mut self) {
        if let Some(&i) = self.view.get(self.cursor) {
            let entry = &self.raw[i];
            if !entry.is_parent {
                self.selection
                    .toggle(&entry.file_name, selectable_size(entry));
            }
        }
        self.move_cursor(1);
    }

    /// Selects every visible entry (files and directories) whose name
    /// matches `mask`.
    pub fn select_mask(&mut self, mask: &Mask) {
        for &i in &self.view {
            let entry = &self.raw[i];
            if !entry.is_parent && mask.matches(&entry.file_name) {
                self.selection
                    .insert(&entry.file_name, selectable_size(entry));
            }
        }
    }

    /// Deselects every entry whose name matches `mask`.
    pub fn deselect_mask(&mut self, mask: &Mask) {
        for &i in &self.view {
            let entry = &self.raw[i];
            if mask.matches(&entry.file_name) {
                self.selection.remove(&entry.file_name);
            }
        }
    }

    /// Flips the selection state of every visible entry.
    pub fn invert_selection(&mut self) {
        for &i in &self.view {
            let entry = &self.raw[i];
            if !entry.is_parent {
                self.selection
                    .toggle(&entry.file_name, selectable_size(entry));
            }
        }
    }

    /// Selects every visible entry.
    pub fn select_all(&mut self) {
        for &i in &self.view {
            let entry = &self.raw[i];
            if !entry.is_parent {
                self.selection
                    .insert(&entry.file_name, selectable_size(entry));
            }
        }
    }

    /// Replaces the selection with the visible entries (never the parent
    /// row) for which `select` returns true.
    pub fn select_where(&mut self, mut select: impl FnMut(&PanelEntry) -> bool) {
        self.selection.clear();
        for &i in &self.view {
            let entry = &self.raw[i];
            if !entry.is_parent && select(entry) {
                self.selection
                    .insert(&entry.file_name, selectable_size(entry));
            }
        }
    }

    /// Deselects everything.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Number of selected entries.
    pub fn selected_count(&self) -> usize {
        self.selection.len()
    }

    /// Total size of selected files (directories count as zero).
    pub fn selected_bytes(&self) -> u64 {
        self.selection.bytes()
    }

    /// Paths an operation should act on: the selected entries in display
    /// order, or, with nothing selected, the cursor entry unless it is the
    /// parent row.
    pub fn targets(&self) -> Vec<PathBuf> {
        if self.selection.is_empty() {
            return self
                .cursor_entry()
                .filter(|e| !e.is_parent)
                .map(|e| vec![e.path.clone()])
                .unwrap_or_default();
        }
        self.entries()
            .filter(|e| self.is_selected(e))
            .map(|e| e.path.clone())
            .collect()
    }
}
