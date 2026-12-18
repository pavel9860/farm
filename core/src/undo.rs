//! The undo journal: what each recent file operation did, in a form that
//! can be reversed.
//!
//! Trash and move jobs report the [`UndoOp`]s that reverse them in
//! [`JobReport::undo`](crate::jobs::JobReport::undo); renames and new
//! folders are recorded by the caller from what
//! [`fileops`](crate::fileops) returns. One user action becomes one
//! [`UndoBatch`] in an [`UndoJournal`]. Undoing a batch runs as a
//! [`JobSpec::Undo`](crate::jobs::JobSpec::Undo) job, which never replaces
//! anything: it refuses the whole batch when a path it would restore to is
//! occupied, and removes a folder it created only while the folder is
//! empty. Copies are not recorded, since undoing one would delete data.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// How many batches an [`UndoJournal`] keeps by default.
pub const DEFAULT_CAPACITY: usize = 50;

/// One reversible step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoOp {
    /// `original` was moved to the trash and now lives at `trashed_as`;
    /// `info_file` is its freedesktop.org `.trashinfo` record, removed on
    /// restore.
    Trashed {
        original: PathBuf,
        trashed_as: PathBuf,
        info_file: Option<PathBuf>,
    },
    /// The entry at `from` was moved to `to`.
    Moved { from: PathBuf, to: PathBuf },
    /// The entry `from` was renamed to `to` within its directory.
    Renamed { from: PathBuf, to: PathBuf },
    /// The directory `path` was created where nothing existed.
    Created { path: PathBuf },
}

impl UndoOp {
    /// The path undoing this step would create, which must be free.
    pub fn restore_target(&self) -> Option<&Path> {
        match self {
            UndoOp::Trashed { original, .. } => Some(original),
            UndoOp::Moved { from, .. } | UndoOp::Renamed { from, .. } => Some(from),
            UndoOp::Created { .. } => None,
        }
    }
}

/// The steps of one user action, undone together in reverse order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoBatch {
    /// What the action was, e.g. `Trash 3 items`.
    pub label: String,
    /// Steps in the order they were done.
    pub ops: Vec<UndoOp>,
}

/// The most recent [`UndoBatch`]es, newest last.
#[derive(Debug, Clone)]
pub struct UndoJournal {
    batches: VecDeque<UndoBatch>,
    capacity: usize,
}

impl Default for UndoJournal {
    fn default() -> Self {
        UndoJournal::new(DEFAULT_CAPACITY)
    }
}

impl UndoJournal {
    /// An empty journal keeping at most `capacity` batches (at least one).
    pub fn new(capacity: usize) -> UndoJournal {
        UndoJournal {
            batches: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// Adds a batch as the newest, dropping the oldest beyond capacity.
    /// A batch without steps is ignored.
    pub fn record(&mut self, label: impl Into<String>, ops: Vec<UndoOp>) {
        if ops.is_empty() {
            return;
        }
        self.batches.push_back(UndoBatch {
            label: label.into(),
            ops,
        });
        while self.batches.len() > self.capacity {
            self.batches.pop_front();
        }
    }

    /// Removes and returns the newest batch, to be undone.
    pub fn take_last(&mut self) -> Option<UndoBatch> {
        self.batches.pop_back()
    }

    /// Batches, newest first.
    pub fn history(&self) -> impl Iterator<Item = &UndoBatch> {
        self.batches.iter().rev()
    }

    /// Number of batches kept.
    pub fn len(&self) -> usize {
        self.batches.len()
    }

    /// True if there is nothing to undo.
    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn created(p: &str) -> Vec<UndoOp> {
        vec![UndoOp::Created { path: p.into() }]
    }

    #[test]
    fn keeps_the_newest_batches_up_to_capacity() {
        let mut j = UndoJournal::new(2);
        j.record("a", created("/a"));
        j.record("empty", Vec::new());
        j.record("b", created("/b"));
        j.record("c", created("/c"));
        let labels: Vec<&str> = j.history().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["c", "b"]);
        assert_eq!(j.take_last().map(|b| b.label), Some("c".into()));
        assert_eq!(j.len(), 1);
    }
}
