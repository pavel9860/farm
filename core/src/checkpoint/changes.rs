//! What differs between a checkpoint and the folder as it is now.

use super::Checkpoint;
use crate::compare::{CompareMode, CompareOptions, Status, compare};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// How an entry changed since the checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// Exists now, did not then.
    Added,
    /// Exists on both sides with different content.
    Modified,
    /// Existed then, gone now.
    Deleted,
}

/// One changed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Path relative to the snapshotted folder.
    pub rel: PathBuf,
    /// What happened to it.
    pub kind: ChangeKind,
    /// It is a folder.
    pub is_dir: bool,
}

/// The entries of the checkpoint's folder that were added, modified or
/// deleted since, folders included, sorted by path (byte order, the same on every platform). Names the checkpoint
/// skipped are left out. Fails with [`io::ErrorKind::Interrupted`] once
/// `cancel` is set.
pub fn changes(checkpoint: &Checkpoint, cancel: &AtomicBool) -> io::Result<Vec<Change>> {
    let options = CompareOptions {
        mode: CompareMode::Content,
        recursive: true,
    };
    let entries = compare(&checkpoint.tree(), &checkpoint.root, options, cancel)?;
    let mut found: Vec<Change> = entries
        .into_iter()
        .filter(|e| !checkpoint.ignores(&e.rel))
        .filter_map(|e| {
            let kind = match e.status {
                Status::LeftOnly => ChangeKind::Deleted,
                Status::RightOnly => ChangeKind::Added,
                Status::Same => return None,
                Status::LeftNewer | Status::RightNewer | Status::Different => ChangeKind::Modified,
            };
            Some(Change {
                rel: e.rel,
                kind,
                is_dir: e.is_dir,
            })
        })
        .collect();
    found.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(found)
}
