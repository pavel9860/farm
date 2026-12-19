//! Re-reading a panel's directory and reporting what changed.

use super::{PanelState, child_toward, selectable_size};
use crate::entry::{self, PanelEntry};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What a [`PanelState::refresh`] found. Name lists are sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshReport {
    /// Names that appeared.
    pub added: Vec<OsString>,
    /// Names that disappeared.
    pub removed: Vec<OsString>,
    /// Names whose kind, size or modification time changed.
    pub modified: Vec<OsString>,
    /// Set when the directory vanished and the panel moved up to this
    /// nearest existing ancestor; the name lists are then empty.
    pub relocated: Option<PathBuf>,
}

impl RefreshReport {
    /// True when nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.modified.is_empty()
            && self.relocated.is_none()
    }
}

fn differs(old: &PanelEntry, new: &PanelEntry) -> bool {
    old.kind != new.kind || old.size != new.size || old.modified != new.modified
}

impl PanelState {
    /// Re-reads the current directory.
    ///
    /// The cursor stays on the same name if it still exists (otherwise it
    /// keeps its row index, clamped); selected names that still exist stay
    /// selected. Added and modified names are recorded in the change marks
    /// (see [`PanelState::is_recently_changed`]). If the directory no
    /// longer exists the panel moves to the nearest existing ancestor and
    /// reports it in [`RefreshReport::relocated`]. Any other read error is
    /// returned with the panel unchanged. A temporary panel re-reads its
    /// listed paths instead, dropping those that no longer exist.
    pub fn refresh(&mut self) -> io::Result<RefreshReport> {
        if let Some(report) = self.refresh_list() {
            return Ok(report);
        }
        if let Some(result) = self.refresh_archive() {
            return result;
        }
        match entry::read_directory(&self.cwd) {
            Ok(raw) => Ok(self.apply_refresh(raw)),
            Err(err) if self.cwd.is_dir() => Err(err),
            Err(err) => self.relocate().ok_or(err),
        }
    }

    /// True when [`PanelState::refresh`] would just re-read `cwd` as a plain
    /// directory, so the read can be done elsewhere and handed to
    /// [`PanelState::apply_read`].
    pub fn is_plain_local(&self) -> bool {
        self.list.is_none() && !self.is_virtual() && !self.is_remote()
    }

    /// Applies a directory read made off-thread for `dir`; false (and
    /// nothing changes) when the panel has moved on since.
    pub fn apply_read(&mut self, dir: &Path, raw: Vec<PanelEntry>) -> Option<RefreshReport> {
        (self.is_plain_local() && self.cwd == dir).then(|| self.apply_refresh(raw))
    }

    fn relocate(&mut self) -> Option<RefreshReport> {
        let (dest, raw) = self.cwd.ancestors().skip(1).find_map(|dir| {
            entry::read_directory(dir)
                .ok()
                .map(|raw| (dir.to_path_buf(), raw))
        })?;
        let old = std::mem::replace(&mut self.cwd, dest);
        self.install_listing(raw);
        if let Some(child) = child_toward(&self.cwd, &old) {
            self.select_name(&child);
        }
        Some(RefreshReport {
            relocated: Some(self.cwd.clone()),
            ..RefreshReport::default()
        })
    }

    pub(super) fn apply_refresh(&mut self, raw: Vec<PanelEntry>) -> RefreshReport {
        let mut report = RefreshReport::default();
        // Selected names whose size changed, with the new size.
        let mut resized: Vec<(&OsStr, u64)> = Vec::new();
        {
            let mut old: HashMap<&OsStr, &PanelEntry> = self
                .raw
                .iter()
                .filter(|e| !e.is_parent)
                .map(|e| (e.file_name.as_os_str(), e))
                .collect();
            for new in raw.iter().filter(|e| !e.is_parent) {
                match old.remove(new.file_name.as_os_str()) {
                    None => report.added.push(new.file_name.clone()),
                    Some(prev) if differs(prev, new) => {
                        report.modified.push(new.file_name.clone());
                        if self.selection.contains(&new.file_name) {
                            resized.push((&new.file_name, selectable_size(new)));
                        }
                    }
                    Some(_) => {}
                }
            }
            report.removed = old.into_keys().map(OsStr::to_os_string).collect();
        }
        for (name, size) in resized {
            self.selection.insert(name, size);
        }
        for name in &report.removed {
            self.selection.remove(name);
            self.recently_changed.remove(name);
        }
        report.added.sort_unstable();
        report.removed.sort_unstable();
        report.modified.sort_unstable();

        let now = Instant::now();
        for name in report.added.iter().chain(&report.modified) {
            self.recently_changed.insert(name.clone(), now);
        }

        let cursor_name = self.cursor_entry().map(|e| e.file_name.clone());
        let previous = self.cursor;
        self.set_raw(raw);
        self.rebuild_view();
        self.restore_cursor(cursor_name.as_deref(), previous);
        report
    }
}
