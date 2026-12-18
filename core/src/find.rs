//! Recursive find by file-name mask and/or file content.
//!
//! The walk is iterative and never aborts on a single failure: unreadable
//! directories and files are recorded in [`FindSummary::errors`] and the
//! walk moves on. Content search streams each file in fixed-size chunks
//! (with an overlap so matches spanning a chunk boundary are found), works
//! on arbitrary bytes, and folds ASCII case only.

use crate::glob::Mask;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, DirEntry, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 64 * 1024;

/// What to look for and how to walk.
#[derive(Debug, Clone)]
pub struct FindOptions {
    /// File-name mask; `None` matches every name.
    pub name: Option<Mask>,
    /// Byte string the file must contain; `None` or empty disables the
    /// content test. With a content test only regular files can match.
    pub content: Option<String>,
    /// Compare content exactly instead of folding ASCII case. The name
    /// mask has its own case setting.
    pub case_sensitive: bool,
    /// Descend into symlinked directories and read symlinked files.
    /// Directories are then de-duplicated by canonical path, which also
    /// breaks symlink cycles. When false, symlinks are leaves matched by
    /// name only.
    pub follow_symlinks: bool,
    /// Skip hidden entries (and everything below hidden directories).
    pub skip_hidden: bool,
    /// Files larger than this are not content-searched.
    pub max_file_size_for_content: u64,
}

impl Default for FindOptions {
    fn default() -> Self {
        FindOptions {
            name: None,
            content: None,
            case_sensitive: false,
            follow_symlinks: false,
            skip_hidden: false,
            max_file_size_for_content: u64::MAX,
        }
    }
}

/// Totals of a finished (or cancelled) search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindSummary {
    /// Number of paths passed to `on_match`.
    pub matches: u64,
    /// Number of directories successfully opened.
    pub dirs_scanned: u64,
    /// Paths that could not be read, with the reason.
    pub errors: Vec<(PathBuf, String)>,
    /// Whether the walk stopped because `cancel` was set.
    pub cancelled: bool,
}

/// Walks the tree under `root`, calling `on_match` for each matching path
/// (directories included when there is no content test). `cancel` is
/// checked between entries and between content chunks.
pub fn find_in_tree(
    root: &Path,
    options: &FindOptions,
    cancel: &AtomicBool,
    mut on_match: impl FnMut(PathBuf),
) -> FindSummary {
    let needle = options
        .content
        .as_deref()
        .filter(|c| !c.is_empty())
        .map(str::as_bytes);
    let mut summary = FindSummary::default();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    if options.follow_symlinks
        && let Ok(canonical) = fs::canonicalize(root)
    {
        visited.insert(canonical);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        let reader = match fs::read_dir(&dir) {
            Ok(reader) => reader,
            Err(err) => {
                summary.errors.push((dir, err.to_string()));
                continue;
            }
        };
        summary.dirs_scanned += 1;
        for item in reader {
            if cancel.load(Ordering::Relaxed) {
                summary.cancelled = true;
                return summary;
            }
            let dirent = match item {
                Ok(dirent) => dirent,
                Err(err) => {
                    summary.errors.push((dir.clone(), err.to_string()));
                    continue;
                }
            };
            let name = dirent.file_name();
            if options.skip_hidden && is_hidden(&dirent, &name) {
                continue;
            }
            let path = dirent.path();
            let file_type = match dirent.file_type() {
                Ok(ft) => ft,
                Err(err) => {
                    summary.errors.push((path, err.to_string()));
                    continue;
                }
            };
            let (is_dir, is_file) = if !file_type.is_symlink() {
                (file_type.is_dir(), file_type.is_file())
            } else if options.follow_symlinks {
                // A dangling link is simply a leaf, not an error.
                fs::metadata(&path).map_or((false, false), |m| (m.is_dir(), m.is_file()))
            } else {
                (false, false)
            };
            let name_ok = options.name.as_ref().is_none_or(|m| m.matches(&name));

            let matched = match needle {
                None => name_ok,
                Some(needle) if name_ok && is_file => {
                    match file_contains(&path, needle, options, cancel) {
                        Ok(found) => found,
                        Err(err) => {
                            summary.errors.push((path.clone(), err.to_string()));
                            false
                        }
                    }
                }
                Some(_) => false,
            };
            if is_dir && should_descend(&path, options.follow_symlinks, &mut visited, &mut summary)
            {
                stack.push(path.clone());
            }
            if matched {
                summary.matches += 1;
                on_match(path);
            }
        }
    }
    summary
}

#[cfg(windows)]
fn is_hidden(dirent: &DirEntry, name: &OsStr) -> bool {
    crate::entry::is_hidden(name, dirent.metadata().ok().as_ref())
}

#[cfg(not(windows))]
fn is_hidden(_dirent: &DirEntry, name: &OsStr) -> bool {
    crate::entry::is_hidden(name, None)
}

/// Decides whether to walk into `dir`. Without symlink following, real
/// directories cannot form cycles. With it, each directory is entered
/// once per canonical path.
fn should_descend(
    dir: &Path,
    follow_symlinks: bool,
    visited: &mut HashSet<PathBuf>,
    summary: &mut FindSummary,
) -> bool {
    if !follow_symlinks {
        return true;
    }
    match fs::canonicalize(dir) {
        Ok(canonical) => visited.insert(canonical),
        Err(err) => {
            summary.errors.push((dir.to_path_buf(), err.to_string()));
            false
        }
    }
}

fn file_contains(
    path: &Path,
    needle: &[u8],
    options: &FindOptions,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() > options.max_file_size_for_content {
        return Ok(false);
    }
    let keep = needle.len() - 1;
    let mut buf = vec![0u8; CHUNK + keep];
    let mut filled = 0;
    loop {
        let read = match file.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        filled += read;
        if contains(&buf[..filled], needle, options.case_sensitive) {
            return Ok(true);
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        // Keep the tail that could be the start of a match spanning into
        // the next chunk.
        if filled > keep {
            buf.copy_within(filled - keep..filled, 0);
            filled = keep;
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8], case_sensitive: bool) -> bool {
    let first = needle[0];
    haystack.windows(needle.len()).any(|window| {
        if case_sensitive {
            window[0] == first && window == needle
        } else {
            window[0].eq_ignore_ascii_case(&first) && window.eq_ignore_ascii_case(needle)
        }
    })
}
