//! F3 on folders: recursive sizes computed in the background, shown in the
//! Size column and counted in the selection total.

use super::App;
use farm_core::dirsize::{DirSize, DirSizer};
use farm_core::entry::PanelEntry;
use farm_core::view::format_size;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The size calculator and the folders of the last F3, whose total is
/// posted when they are all done.
#[derive(Default)]
pub(super) struct DirSizes {
    sizer: DirSizer,
    /// Folders of the last F3 still to report.
    batch: HashSet<PathBuf>,
    /// What the last F3 measured, for the message.
    label: String,
    total: DirSize,
    failure: Option<String>,
}

impl App {
    /// The computed recursive size of the directory `entry`, if known and
    /// still current.
    pub fn dir_size(&self, entry: &PanelEntry) -> Option<DirSize> {
        if entry.is_parent || !entry.is_dir() {
            return None;
        }
        self.sizes.sizer.get(&entry.path, entry.modified)
    }

    /// Whether folder sizes are being computed.
    pub fn sizes_computing(&self) -> bool {
        self.sizes.sizer.is_busy()
    }

    /// Selected bytes of panel `i`, including the computed sizes of
    /// selected directories.
    pub fn selected_bytes(&self, i: usize) -> u64 {
        let panel = self.panel(i);
        let dirs: u64 = panel
            .entries()
            .filter(|e| e.is_dir() && panel.is_selected(e))
            .filter_map(|e| self.dir_size(e))
            .map(|s| s.bytes)
            .sum();
        panel.selected_bytes() + dirs
    }

    /// F3 on a directory: computes the sizes of the selected directories,
    /// or of the cursor directory when none is selected.
    pub(super) fn compute_dir_sizes(&mut self) {
        let panel = self.active_panel();
        let mut dirs: Vec<PathBuf> = panel
            .entries()
            .filter(|e| e.is_dir() && panel.is_selected(e))
            .map(|e| e.path.clone())
            .collect();
        if dirs.is_empty() {
            dirs.extend(
                panel
                    .cursor_entry()
                    .filter(|e| e.is_dir() && !e.is_parent)
                    .map(|e| e.path.clone()),
            );
        }
        if dirs.is_empty() {
            return;
        }
        for dir in &dirs {
            self.sizes.sizer.request(dir);
        }
        self.sizes.label = match dirs.as_slice() {
            [one] => one
                .file_name()
                .unwrap_or(one.as_os_str())
                .to_string_lossy()
                .into_owned(),
            many => format!("{} folders", many.len()),
        };
        self.sizes.batch = dirs.into_iter().collect();
        self.sizes.total = DirSize::default();
        self.sizes.failure = None;
        self.info("Computing folder sizes… (Esc stops)");
    }

    /// Collects finished sizes; once the last F3's folders are all done,
    /// posts their total.
    pub(super) fn poll_dir_sizes(&mut self) {
        let finished = self.sizes.sizer.poll();
        if finished.is_empty() {
            return;
        }
        self.dirty = true;
        let sizes = &mut self.sizes;
        for (dir, outcome) in finished {
            if !sizes.batch.remove(&dir) {
                continue;
            }
            match outcome {
                Ok(s) => {
                    let t = &mut sizes.total;
                    t.bytes += s.bytes;
                    t.files += s.files;
                    t.dirs += s.dirs;
                    t.unreadable += s.unreadable;
                }
                Err(err) => {
                    sizes
                        .failure
                        .get_or_insert(format!("{}: {err}", dir.display()));
                }
            }
        }
        if !sizes.batch.is_empty() || sizes.label.is_empty() {
            return;
        }
        let label = std::mem::take(&mut sizes.label);
        if let Some(failure) = sizes.failure.take() {
            self.error(failure);
            return;
        }
        let total = sizes.total;
        let mut text = format!(
            "{label}: {} in {} files, {} folders",
            format_size(total.bytes),
            total.files,
            total.dirs
        );
        if total.unreadable > 0 {
            text.push_str(&format!(", {} unreadable", total.unreadable));
        }
        self.info(text);
    }

    /// Esc while sizes are computed: stops. Returns whether it did.
    pub(super) fn cancel_dir_sizes(&mut self) -> bool {
        if !self.sizes.sizer.is_busy() {
            return false;
        }
        self.sizes.sizer.cancel();
        self.sizes.batch.clear();
        self.sizes.label.clear();
        self.info("Folder size calculation stopped");
        true
    }

    /// Drops sizes made stale by a change directly inside `dir`.
    pub(super) fn invalidate_dir_sizes(&mut self, dir: &Path) {
        self.sizes.sizer.invalidate(dir);
    }

    /// Drops every computed size, e.g. after a file operation finished.
    pub(super) fn clear_dir_sizes(&mut self) {
        self.sizes.sizer.clear();
    }
}
