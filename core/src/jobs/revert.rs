//! Undo jobs: reverse an [`UndoBatch`] without replacing anything.

use super::plan;
use super::transfer::Transfer;
use super::worker::{Ctx, Flow};
use crate::fileops::rename_entry;
use crate::rename::{fold, rename_all};
use crate::undo::{UndoBatch, UndoOp};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Reverses `batch`, newest step first. Consecutive renames are reversed
/// together as one batch rename, so chains and swaps come back whole.
/// Steps not reversed end up in [`Ctx::undo`].
pub(crate) fn run(ctx: &mut Ctx, batch: UndoBatch) {
    let ops = drop_impossible(ctx, batch.ops);
    if let Some(occupied) = first_occupied(&ops) {
        ctx.refuse(
            &occupied,
            format!("{} already exists; nothing was undone", occupied.display()),
        );
        ctx.undo = ops;
        return;
    }
    let sources = ops.iter().filter_map(|op| match op {
        UndoOp::Trashed { trashed_as, .. } => Some(trashed_as.as_path()),
        UndoOp::Moved { to, .. } => Some(to.as_path()),
        UndoOp::Renamed { .. } | UndoOp::Created { .. } => None,
    });
    let Some(subtrees) = plan::scan(ctx, sources, true) else {
        ctx.undo = ops;
        return;
    };
    ctx.start_running();
    let mut transfer = Transfer::new(true, subtrees);
    let mut left: Vec<UndoOp> = Vec::new();
    let mut pending = ops;
    while !pending.is_empty() {
        let group = pending.split_off(group_start(&pending));
        let flow = if ctx.cancelled() {
            Flow::Stop
        } else if let [op] = group.as_slice() {
            reverse(ctx, &mut transfer, op)
        } else {
            reverse_renames(ctx, &group)
        };
        if flow != Flow::Done {
            left.extend(group.into_iter().rev());
        }
        if flow == Flow::Stop {
            break;
        }
    }
    left.extend(pending.into_iter().rev());
    left.reverse();
    ctx.undo = left;
}

/// Removes the steps that can never be undone, each reported once: the
/// entry to move back is gone, or the trash record no longer belongs to
/// it (the trash was emptied and its name reused). Keeping them would make
/// every later Ctrl+Z fail on them and never reach older actions. A
/// created folder that is already gone needs no undoing.
fn drop_impossible(ctx: &mut Ctx, ops: Vec<UndoOp>) -> Vec<UndoOp> {
    ops.into_iter()
        .filter(|op| {
            if let UndoOp::Created { path } = op {
                return fs::symlink_metadata(path).is_ok();
            }
            let Some(source) = restore_source(op) else {
                return true;
            };
            match fs::symlink_metadata(source) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    ctx.record_skip(
                        source,
                        format!("{} is gone; this step cannot be undone", source.display()),
                    );
                    return false;
                }
                _ => {}
            }
            let UndoOp::Trashed {
                original,
                trashed_as,
                info_file: Some(info),
            } = op
            else {
                return true;
            };
            match super::trash::record_names(info, original) {
                Ok(true) => true,
                Ok(false) => {
                    ctx.record_skip(
                        trashed_as,
                        format!(
                            "the trash no longer holds the item from {}",
                            original.display()
                        ),
                    );
                    false
                }
                // Unreadable for now: keep the step for another try.
                Err(_) => true,
            }
        })
        .collect()
}

/// Where the newest group of `ops` starts: the run of renames at its end,
/// or else its last step alone.
fn group_start(ops: &[UndoOp]) -> usize {
    let is_rename = |op: &UndoOp| matches!(op, UndoOp::Renamed { .. });
    let renames = ops.iter().rev().take_while(|op| is_rename(op)).count();
    ops.len() - renames.max(1)
}

/// The path an undo step takes its entry from, which it leaves free.
fn restore_source(op: &UndoOp) -> Option<&Path> {
    match op {
        UndoOp::Trashed { trashed_as, .. } => Some(trashed_as),
        UndoOp::Moved { to, .. } | UndoOp::Renamed { to, .. } => Some(to),
        UndoOp::Created { .. } => None,
    }
}

/// The first path that undoing `ops` would have to create but that is
/// taken by an entry the batch itself does not move away first.
fn first_occupied(ops: &[UndoOp]) -> Option<PathBuf> {
    let mut vacated: HashSet<PathBuf> = HashSet::new();
    let mut filled: HashSet<PathBuf> = HashSet::new();
    let mut rest = ops;
    while !rest.is_empty() {
        let (head, group) = rest.split_at(group_start(rest));
        rest = head;
        for source in group.iter().filter_map(restore_source) {
            let key = fold(source);
            filled.remove(&key);
            vacated.insert(key);
        }
        for target in group.iter().filter_map(UndoOp::restore_target) {
            let key = fold(target);
            let taken = filled.contains(&key)
                || (!vacated.contains(&key) && fs::symlink_metadata(target).is_ok());
            if taken {
                return Some(target.to_path_buf());
            }
            vacated.remove(&key);
            filled.insert(key);
        }
    }
    None
}

/// Reverses a run of renames (in the order they were done) as one batch
/// rename that never replaces anything and rolls back on failure.
fn reverse_renames(ctx: &mut Ctx, group: &[UndoOp]) -> Flow {
    let pairs: Vec<(PathBuf, PathBuf)> = group
        .iter()
        .rev()
        .filter_map(|op| match op {
            UndoOp::Renamed { from, to } => Some((to.clone(), from.clone())),
            _ => None,
        })
        .collect();
    let Some((first, _)) = pairs.first() else {
        return Flow::Done;
    };
    let first = first.clone();
    let result = ctx.attempt(&first, "cannot rename back", |_| {
        rename_all(&pairs).map(drop).map_err(|e| {
            let kind = e.error.kind();
            io::Error::new(kind, e.to_string())
        })
    });
    match result {
        Ok(()) => Flow::Done,
        Err(flow) => flow,
    }
}

/// Reverses one step.
fn reverse(ctx: &mut Ctx, transfer: &mut Transfer, op: &UndoOp) -> Flow {
    match op {
        UndoOp::Trashed {
            original,
            trashed_as,
            info_file,
        } => {
            if let Some(info) = info_file
                && let Err(e) = super::trash::record_names(info, original)
            {
                ctx.record_skip(info, format!("cannot read trash record: {e}"));
                return Flow::Skipped;
            }
            let flow = move_back(ctx, transfer, trashed_as, original);
            if flow == Flow::Done
                && let Some(info) = info_file
            {
                // The item is back; a leftover record only clutters the
                // trash listing, so it is reported but not retried.
                if let Err(e) = fs::remove_file(info) {
                    ctx.record_skip(info, format!("cannot remove trash record: {e}"));
                }
            }
            flow
        }
        UndoOp::Moved { from, to } => move_back(ctx, transfer, to, from),
        UndoOp::Renamed { from, to } => {
            let Some(name) = from.file_name() else {
                ctx.record_skip(from, "cannot rename back: no file name".into());
                return Flow::Skipped;
            };
            match ctx.attempt(to, "cannot rename back", |_| rename_entry(to, name)) {
                Ok(_) => Flow::Done,
                Err(flow) => flow,
            }
        }
        UndoOp::Created { path } => {
            match ctx.attempt(path, "cannot remove created folder", |_| {
                remove_empty_dir(path)
            }) {
                Ok(()) => Flow::Done,
                Err(flow) => flow,
            }
        }
    }
}

/// Moves `src` back to `dst`, recreating `dst`'s missing parents.
fn move_back(ctx: &mut Ctx, transfer: &mut Transfer, src: &Path, dst: &Path) -> Flow {
    if let Some(parent) = dst.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(flow) = ctx.attempt(parent, "cannot recreate folder", |_| {
            fs::create_dir_all(parent)
        })
    {
        return flow;
    }
    let flow = transfer.item(ctx, src, dst);
    // Steps that would redo this undo are not offered.
    ctx.undo.clear();
    flow
}

fn remove_empty_dir(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is no longer a folder", path.display()),
        ));
    }
    if fs::read_dir(path)?.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::DirectoryNotEmpty,
            format!("{} is not empty; left in place", path.display()),
        ));
    }
    fs::remove_dir(path)
}
