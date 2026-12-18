//! Folder history (Alt+F12): directories visited by either panel, most
//! recent last, without duplicates, capped in length.
//!
//! Stored as `folder_history.txt`, one [escaped](crate::state::escape_path)
//! path per line, oldest first.

use crate::state::{escape_path, unescape_path};
use std::path::{Path, PathBuf};

/// File name of the history file inside the data directory.
pub const FILE_NAME: &str = "folder_history.txt";

/// Default number of directories kept.
pub const DEFAULT_CAPACITY: usize = 200;

/// The folder history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirHistory {
    dirs: Vec<PathBuf>,
    capacity: usize,
}

impl DirHistory {
    /// An empty history keeping at most `capacity` directories (at least 1).
    pub fn new(capacity: usize) -> DirHistory {
        DirHistory {
            dirs: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    /// Directories, oldest first.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// Records a visit: `dir` moves to the end, the oldest entries are
    /// dropped beyond the capacity.
    pub fn push(&mut self, dir: &Path) {
        self.dirs.retain(|d| d != dir);
        self.dirs.push(dir.to_path_buf());
        let excess = self.dirs.len().saturating_sub(self.capacity);
        self.dirs.drain(..excess);
    }

    /// Forgets `dir`.
    pub fn remove(&mut self, dir: &Path) {
        self.dirs.retain(|d| d != dir);
    }

    /// The file content: one escaped path per line, oldest first.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for line in self.dirs.iter().filter_map(|d| escape_path(d)) {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    /// Parses [`to_text`](Self::to_text)'s format into a history of
    /// `capacity`. Returns it with the number of lines skipped as
    /// malformed or relative; blank lines are ignored.
    pub fn from_text(text: &str, capacity: usize) -> (DirHistory, usize) {
        let mut history = DirHistory::new(capacity);
        let mut skipped = 0;
        for line in text.lines().filter(|l| !l.is_empty()) {
            match unescape_path(line).filter(|p| p.is_absolute()) {
                Some(path) => history.push(&path),
                None => skipped += 1,
            }
        }
        (history, skipped)
    }
}
