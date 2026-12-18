//! Carrying out a batch of renames within directories: chains and cycles
//! are ordered or broken through temporary names, nothing existing is
//! ever replaced, and a failure rolls back what was already done.

use super::{RenamePlan, fold};
use crate::fileops::{free_numbered_path, rename_entry};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Prefix of the temporary names used to break rename cycles.
const TEMP_NAME: &str = ".farm-rename";

/// A batch rename that failed part-way.
#[derive(Debug)]
pub struct ApplyError {
    /// The entry whose rename failed.
    pub path: PathBuf,
    /// Why it failed.
    pub error: io::Error,
    /// Renames that could not be undone during rollback, with the path
    /// each entry was left at.
    pub rollback_errors: Vec<(PathBuf, io::Error)>,
}

impl ApplyError {
    /// Whether every rename done before the failure was undone.
    pub fn rolled_back(&self) -> bool {
        self.rollback_errors.is_empty()
    }
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.error)?;
        if !self.rolled_back() {
            write!(
                f,
                " ({} rename(s) could not be undone)",
                self.rollback_errors.len()
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ApplyError {}

/// Applies the changes of `plan`. Refuses a plan with blocking problems.
/// Returns the `(from, to)` pairs performed, which [`rename_all`] can undo
/// when given them reversed.
pub fn apply(plan: &RenamePlan) -> Result<Vec<(PathBuf, PathBuf)>, ApplyError> {
    if plan.is_blocked() {
        return Err(ApplyError {
            path: plan.items.first().map(|i| i.0.clone()).unwrap_or_default(),
            error: io::Error::new(io::ErrorKind::InvalidInput, "the plan has problems"),
            rollback_errors: Vec::new(),
        });
    }
    let pairs: Vec<(PathBuf, PathBuf)> = plan
        .changes()
        .map(|(from, to)| (from.to_path_buf(), to))
        .collect();
    rename_all(&pairs)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Visiting,
    Done,
}

struct Item {
    original: PathBuf,
    current: PathBuf,
    target: PathBuf,
}

fn name_of(path: &Path) -> io::Result<&OsStr> {
    path.file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))
}

/// Renames each `from` to `to` (both in the same directory) as one batch.
///
/// Entries are renamed in an order where each target is free when its
/// turn comes: in `a → b, b → c`, `b` goes first. Cycles such as the swap
/// `a → b, b → a` are broken by moving one entry to a temporary name in
/// the same directory. Every step refuses to replace an existing entry.
/// If a step fails, every step already performed is undone in reverse
/// order and the error is returned. On success the `(from, to)` pairs are
/// returned in the order completed; pairs with `from == to` are skipped.
pub fn rename_all(pairs: &[(PathBuf, PathBuf)]) -> Result<Vec<(PathBuf, PathBuf)>, ApplyError> {
    let mut items = Vec::with_capacity(pairs.len());
    for (from, to) in pairs {
        if from == to {
            continue;
        }
        if from.parent() != to.parent() || name_of(to).is_err() {
            return Err(ApplyError {
                path: from.clone(),
                error: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a batch rename must stay in the same directory",
                ),
                rollback_errors: Vec::new(),
            });
        }
        items.push(Item {
            original: from.clone(),
            current: from.clone(),
            target: to.clone(),
        });
    }
    let mut steps: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut done = Vec::with_capacity(items.len());
    match run(&mut items, &mut steps, &mut done) {
        Ok(()) => Ok(done),
        Err((path, error)) => Err(ApplyError {
            path,
            error,
            rollback_errors: roll_back(&steps),
        }),
    }
}

fn run(
    items: &mut [Item],
    steps: &mut Vec<(PathBuf, PathBuf)>,
    done: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), (PathBuf, io::Error)> {
    let mut by_current: HashMap<PathBuf, usize> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (fold(&item.current), i))
        .collect();
    let mut state = vec![State::Pending; items.len()];
    for start in 0..items.len() {
        let mut stack = vec![start];
        while let Some(&i) = stack.last() {
            if state[i] == State::Done {
                stack.pop();
                continue;
            }
            state[i] = State::Visiting;
            let blocker = by_current
                .get(&fold(&items[i].target))
                .copied()
                .filter(|&j| j != i && state[j] != State::Done);
            match blocker {
                Some(j) if state[j] == State::Visiting => {
                    let item = &mut items[j];
                    let fail = |e| (item.current.clone(), e);
                    let dir = item.current.parent().unwrap_or(Path::new("."));
                    let temp = free_numbered_path(dir, OsStr::new(TEMP_NAME)).map_err(fail)?;
                    let temp_name = name_of(&temp).map_err(fail)?;
                    let moved = rename_entry(&item.current, temp_name).map_err(fail)?;
                    steps.push((item.current.clone(), moved.clone()));
                    by_current.remove(&fold(&item.current));
                    by_current.insert(fold(&moved), j);
                    item.current = moved;
                }
                Some(j) => stack.push(j),
                None => {
                    let item = &items[i];
                    let fail = |e| (item.current.clone(), e);
                    let name = name_of(&item.target).map_err(fail)?;
                    let renamed = rename_entry(&item.current, name).map_err(fail)?;
                    steps.push((item.current.clone(), renamed.clone()));
                    done.push((item.original.clone(), renamed));
                    by_current.remove(&fold(&item.current));
                    state[i] = State::Done;
                    stack.pop();
                }
            }
        }
    }
    Ok(())
}

/// Undoes `steps` in reverse order; returns what could not be undone.
fn roll_back(steps: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, io::Error)> {
    let mut errors = Vec::new();
    for (from, to) in steps.iter().rev() {
        let result = name_of(from).and_then(|name| rename_entry(to, name));
        if let Err(e) = result {
            errors.push((to.clone(), e));
        }
    }
    errors
}
