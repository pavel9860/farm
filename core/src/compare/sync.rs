//! Folder synchronisation planned from a comparison: which entries to copy
//! in which direction and which orphans to trash, and the jobs that do it.

use super::{CompareEntry, Status};
use crate::jobs::{ConflictPolicy, JobSpec};
use std::collections::BTreeMap;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

/// Which way files may flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncDirection {
    /// Missing and newer files are copied both ways.
    #[default]
    Both,
    /// Only from left to right; the left side is the master.
    LeftToRight,
    /// Only from right to left; the right side is the master.
    RightToLeft,
}

/// What to do with one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    /// Copy the left entry over to the right.
    CopyToRight,
    /// Copy the right entry over to the left.
    CopyToLeft,
    /// Move the left entry to the trash.
    TrashLeft,
    /// Move the right entry to the trash.
    TrashRight,
}

/// One entry of a synchronisation plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncItem {
    /// Path relative to the compared directories.
    pub rel: PathBuf,
    /// How it compared.
    pub status: Status,
    /// What will be done; `None` leaves it alone.
    pub action: Option<SyncAction>,
    /// A directory (copied or trashed as a whole).
    pub is_dir: bool,
}

impl SyncItem {
    /// The actions that make sense for this entry, in cycling order,
    /// ending with `None`.
    pub fn choices(&self) -> &'static [Option<SyncAction>] {
        use SyncAction::*;
        match self.status {
            Status::LeftOnly => &[Some(CopyToRight), Some(TrashLeft), None],
            Status::RightOnly => &[Some(CopyToLeft), Some(TrashRight), None],
            Status::Same => &[None],
            _ => &[Some(CopyToRight), Some(CopyToLeft), None],
        }
    }

    /// Switches to the next of [`choices`](Self::choices).
    pub fn cycle(&mut self) {
        let choices = self.choices();
        let at = choices.iter().position(|c| *c == self.action).unwrap_or(0);
        self.action = choices[(at + 1) % choices.len()];
    }
}

/// Plans a synchronisation: every entry that is not [`Status::Same`] gets
/// an item. Missing and newer entries are copied in the allowed
/// direction(s); entries that differ without a newer side are left alone;
/// with `trash_orphans` and a one-way direction, entries missing on the
/// master side are trashed. The default actions can be changed per item.
pub fn plan_sync(
    entries: &[CompareEntry],
    direction: SyncDirection,
    trash_orphans: bool,
) -> Vec<SyncItem> {
    use SyncAction::*;
    use SyncDirection::*;
    let to_right = direction != RightToLeft;
    let to_left = direction != LeftToRight;
    entries
        .iter()
        .filter(|e| e.status != Status::Same)
        .map(|e| {
            let action = match e.status {
                Status::LeftOnly if to_right => Some(CopyToRight),
                Status::LeftOnly if trash_orphans => Some(TrashLeft),
                Status::RightOnly if to_left => Some(CopyToLeft),
                Status::RightOnly if trash_orphans => Some(TrashRight),
                Status::LeftNewer if to_right => Some(CopyToRight),
                Status::RightNewer if to_left => Some(CopyToLeft),
                _ => None,
            };
            SyncItem {
                rel: e.rel.clone(),
                status: e.status,
                action,
                is_dir: e.is_dir,
            }
        })
        .collect()
}

/// `dir` with a trailing separator, which tells a copy job that the
/// destination is a directory.
fn as_dir(dir: &Path) -> PathBuf {
    let mut s = dir.as_os_str().to_os_string();
    if !s.to_string_lossy().ends_with(MAIN_SEPARATOR_STR) {
        s.push(MAIN_SEPARATOR_STR);
    }
    PathBuf::from(s)
}

/// How a copy may treat an entry already at its destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Replace {
    /// Nothing was there when compared: replace nothing.
    Never,
    /// The destination was older: replace it only while it still is.
    IfNewer,
    /// The user chose to copy over a copy that is not older.
    Always,
}

impl Replace {
    fn policy(self) -> ConflictPolicy {
        match self {
            Replace::Never => ConflictPolicy::Skip,
            Replace::IfNewer => ConflictPolicy::OverwriteIfNewer,
            Replace::Always => ConflictPolicy::Overwrite,
        }
    }
}

/// The jobs carrying out `items` between `left` and `right`.
///
/// Copies are grouped into one job per direction, destination directory
/// and conflict policy. An entry found on one side only is copied without
/// replacing anything ([`ConflictPolicy::Skip`]), so an entry that
/// appeared at the destination after the comparison is kept. A newer copy
/// only replaces an older destination
/// ([`ConflictPolicy::OverwriteIfNewer`]), so a file changed after the
/// comparison is not clobbered. A copy the user chose against the
/// comparison (entries that differ without a newer side, or the older
/// side copied over the newer) overwrites ([`ConflictPolicy::Overwrite`]).
/// Trashing is one job per side, after the copies.
pub fn sync_jobs(items: &[SyncItem], left: &Path, right: &Path) -> Vec<(JobSpec, ConflictPolicy)> {
    type Key = (bool, PathBuf, Replace);
    let mut copies: BTreeMap<Key, Vec<PathBuf>> = BTreeMap::new();
    let (mut trash_left, mut trash_right) = (Vec::new(), Vec::new());
    for item in items {
        let Some(action) = item.action else {
            continue;
        };
        let parent = item.rel.parent().unwrap_or(Path::new(""));
        let replace = |newer_source: Status| match item.status {
            Status::LeftOnly | Status::RightOnly => Replace::Never,
            status if status == newer_source => Replace::IfNewer,
            _ => Replace::Always,
        };
        match action {
            SyncAction::CopyToRight => copies
                .entry((true, right.join(parent), replace(Status::LeftNewer)))
                .or_default()
                .push(left.join(&item.rel)),
            SyncAction::CopyToLeft => copies
                .entry((false, left.join(parent), replace(Status::RightNewer)))
                .or_default()
                .push(right.join(&item.rel)),
            SyncAction::TrashLeft => trash_left.push(left.join(&item.rel)),
            SyncAction::TrashRight => trash_right.push(right.join(&item.rel)),
        }
    }
    let mut jobs: Vec<(JobSpec, ConflictPolicy)> = copies
        .into_iter()
        .rev()
        .map(|((_, dest, replace), sources)| {
            let dest = as_dir(&dest);
            (JobSpec::Copy { sources, dest }, replace.policy())
        })
        .collect();
    for paths in [trash_left, trash_right] {
        if !paths.is_empty() {
            jobs.push((JobSpec::Trash { paths }, ConflictPolicy::Ask));
        }
    }
    jobs
}
