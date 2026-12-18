//! Destination resolution, up-front validation, and the scanning phase.

use super::worker::Ctx;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Source/target pairs of a copy or move job.
pub(crate) struct Plan {
    pub items: Vec<(PathBuf, PathBuf)>,
    /// Directory to create (with parents) before processing the items.
    pub create_dir: Option<PathBuf>,
}

/// Resolves where each source goes (Far F5/F6 rules) and refuses jobs
/// that would copy or move something into or onto itself. On refusal
/// returns the offending path and the reason.
pub(crate) fn plan(
    sources: &[PathBuf],
    dest: &Path,
    is_move: bool,
) -> Result<Plan, (PathBuf, String)> {
    let verb = if is_move { "move" } else { "copy" };
    let dir_syntax = ends_with_separator(dest);
    let several = sources.len() > 1;
    let (into_dir, create_dir) = match fs::metadata(dest) {
        Ok(meta) if meta.is_dir() => (true, None),
        Ok(_) if dir_syntax || several => {
            return Err((dest.to_path_buf(), "destination is not a directory".into()));
        }
        Ok(_) => (false, None),
        Err(_) if dir_syntax || several => (true, Some(dest.to_path_buf())),
        Err(_) => (false, missing_parent(dest)),
    };
    let mut items = Vec::with_capacity(sources.len());
    for src in sources {
        let target = if into_dir {
            match src.file_name() {
                Some(name) => dest.join(name),
                None => return Err((src.clone(), format!("cannot {verb} an entry with no name"))),
            }
        } else {
            dest.to_path_buf()
        };
        if let Err(reason) = check_not_into_self(src, &target, verb) {
            return Err((src.clone(), reason));
        }
        items.push((src.clone(), target));
    }
    Ok(Plan { items, create_dir })
}

fn ends_with_separator(path: &Path) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .last()
        .is_some_and(|&b| std::path::is_separator(char::from(b)))
}

fn missing_parent(path: &Path) -> Option<PathBuf> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty())?;
    match fs::symlink_metadata(parent) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(parent.to_path_buf()),
        _ => None,
    }
}

fn check_not_into_self(src: &Path, target: &Path, verb: &str) -> Result<(), String> {
    // A missing source is reported (and retryable) during the run.
    let Ok(src_meta) = fs::symlink_metadata(src) else {
        return Ok(());
    };
    if src_meta.is_dir() {
        let Ok(src_canon) = fs::canonicalize(src) else {
            return Ok(());
        };
        if resolve_lenient(target).starts_with(&src_canon) {
            return Err(format!("cannot {verb} a directory into itself"));
        }
    } else if let Ok(target_meta) = fs::symlink_metadata(target)
        && same_entry(src, &src_meta, target, &target_meta)
    {
        return Err(format!("cannot {verb} a file onto itself"));
    }
    Ok(())
}

/// Canonical form of `path`, which need not exist: its longest existing
/// ancestor is canonicalized and the remaining components appended.
fn resolve_lenient(path: &Path) -> PathBuf {
    let mut rest: Vec<OsString> = Vec::new();
    let mut existing = path;
    loop {
        let probe = if existing.as_os_str().is_empty() {
            Path::new(".")
        } else {
            existing
        };
        if let Ok(mut resolved) = fs::canonicalize(probe) {
            resolved.extend(rest.iter().rev());
            return resolved;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(unix)]
fn same_entry(_: &Path, a: &fs::Metadata, _: &Path, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_entry(a: &Path, _: &fs::Metadata, b: &Path, _: &fs::Metadata) -> bool {
    fn entry(p: &Path) -> Option<String> {
        let parent = fs::canonicalize(p.parent()?).ok()?;
        Some(parent.join(p.file_name()?).to_string_lossy().to_lowercase())
    }
    matches!((entry(a), entry(b)), (Some(x), Some(y)) if x == y)
}

/// File and byte counts of a subtree.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Totals {
    pub files: u64,
    pub bytes: u64,
}

/// Counts every non-directory entry and regular-file byte under `roots`
/// into the job's totals, without following symbolic links. With
/// `per_dir`, also returns the subtree totals of every directory seen.
/// Returns `None` if the job was cancelled. Unreadable entries are left
/// out; the run phase reports them.
pub(crate) fn scan<'a>(
    ctx: &mut Ctx,
    roots: impl IntoIterator<Item = &'a Path>,
    per_dir: bool,
) -> Option<HashMap<PathBuf, Totals>> {
    // Pre-order list of directories with their parent's index.
    let mut dirs: Vec<(PathBuf, Option<usize>, Totals)> = Vec::new();
    let mut pending: Vec<usize> = Vec::new();
    for root in roots {
        let Ok(meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if meta.is_dir() {
            dirs.push((root.to_path_buf(), None, Totals::default()));
            pending.push(dirs.len() - 1);
        } else {
            count(ctx, &meta);
        }
    }
    while let Some(index) = pending.pop() {
        if ctx.cancelled() {
            return None;
        }
        let dir = dirs[index].0.clone();
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if ctx.cancelled() {
                return None;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                dirs.push((entry.path(), Some(index), Totals::default()));
                pending.push(dirs.len() - 1);
            } else {
                let totals = &mut dirs[index].2;
                totals.files += 1;
                if meta.is_file() {
                    totals.bytes += meta.len();
                }
                count(ctx, &meta);
            }
        }
        ctx.tick();
    }
    if !per_dir {
        return Some(HashMap::new());
    }
    for i in (0..dirs.len()).rev() {
        if let Some(parent) = dirs[i].1 {
            let child = dirs[i].2;
            dirs[parent].2.files += child.files;
            dirs[parent].2.bytes += child.bytes;
        }
    }
    Some(dirs.into_iter().map(|(p, _, t)| (p, t)).collect())
}

/// Names of the entries of `dir`, sorted.
pub(crate) fn read_names(dir: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

fn count(ctx: &mut Ctx, meta: &fs::Metadata) {
    ctx.progress.files_total += 1;
    if meta.is_file() {
        ctx.progress.bytes_total += meta.len();
    }
    ctx.tick();
}
