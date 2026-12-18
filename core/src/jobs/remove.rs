//! Delete and trash jobs.

use super::plan;
use super::worker::{Ctx, Flow};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use super::delete_at::delete_item;
#[cfg(not(unix))]
use by_path::delete_item;

/// Deletes `paths` recursively, never following symbolic links.
pub(crate) fn run_delete(ctx: &mut Ctx, paths: &[PathBuf]) {
    if plan::scan(ctx, paths.iter().map(PathBuf::as_path), false).is_none() {
        return;
    }
    ctx.start_running();
    for path in paths {
        if delete_item(ctx, path) == Flow::Stop {
            return;
        }
    }
}

/// Moves each of `paths` to the trash.
pub(crate) fn run_trash(ctx: &mut Ctx, paths: &[PathBuf]) {
    ctx.progress.files_total = paths.len() as u64;
    ctx.start_running();
    for path in paths {
        if ctx.cancelled() {
            return;
        }
        ctx.progress.current = Some(path.clone());
        match ctx.attempt(path, "cannot move to trash", |_| {
            super::trash::move_to_trash_undoable(path)
        }) {
            Ok(restore) => {
                ctx.undo.extend(restore);
                ctx.progress.files_done += 1;
                ctx.tick();
            }
            Err(Flow::Stop) => return,
            Err(_) => {}
        }
    }
}

/// Removes a file or symbolic link (never its target).
pub(crate) fn remove_non_dir(path: &Path, meta: &Metadata) -> io::Result<()> {
    #[cfg(windows)]
    if std::os::windows::fs::FileTypeExt::is_symlink_dir(&meta.file_type()) {
        return fs::remove_dir(path);
    }
    #[cfg(not(windows))]
    let _ = meta;
    fs::remove_file(path)
}

/// Recursive delete by path, for platforms without directory-relative
/// calls. Symbolic links are never followed, but a directory swapped for
/// a link between being examined and being listed is not detected.
#[cfg(not(unix))]
mod by_path {
    use super::super::plan::read_names;
    use super::super::worker::{Ctx, Flow};
    use super::remove_non_dir;
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A directory whose entries are being deleted.
    struct Frame {
        path: PathBuf,
        names: std::vec::IntoIter<OsString>,
        /// Every entry below was deleted, so the directory can be removed.
        complete: bool,
    }

    pub(super) fn delete_item(ctx: &mut Ctx, root: &Path) -> Flow {
        let mut stack: Vec<Frame> = Vec::new();
        if delete_entry(ctx, root, &mut stack) == Flow::Stop {
            return Flow::Stop;
        }
        while let Some(top) = stack.last_mut() {
            if ctx.cancelled() {
                return Flow::Stop;
            }
            let flow = if let Some(name) = top.names.next() {
                let path = top.path.join(&name);
                let parent = stack.len() - 1;
                let flow = delete_entry(ctx, &path, &mut stack);
                if flow == Flow::Skipped {
                    stack[parent].complete = false;
                }
                flow
            } else if let Some(frame) = stack.pop() {
                let flow = if frame.complete {
                    match ctx.attempt(&frame.path, "cannot remove directory", |_| {
                        fs::remove_dir(&frame.path)
                    }) {
                        Ok(()) => Flow::Done,
                        Err(flow) => flow,
                    }
                } else {
                    Flow::Skipped
                };
                if flow == Flow::Skipped
                    && let Some(parent) = stack.last_mut()
                {
                    parent.complete = false;
                }
                flow
            } else {
                Flow::Done
            };
            if flow == Flow::Stop {
                return Flow::Stop;
            }
        }
        Flow::Done
    }

    /// Deletes a non-directory, or pushes a frame for a directory.
    fn delete_entry(ctx: &mut Ctx, path: &Path, stack: &mut Vec<Frame>) -> Flow {
        let meta = match ctx.attempt(path, "cannot read", |_| fs::symlink_metadata(path)) {
            Ok(meta) => meta,
            Err(flow) => return flow,
        };
        ctx.progress.current = Some(path.to_path_buf());
        if meta.is_dir() {
            return match ctx.attempt(path, "cannot read directory", |_| read_names(path)) {
                Ok(names) => {
                    stack.push(Frame {
                        path: path.to_path_buf(),
                        names: names.into_iter(),
                        complete: true,
                    });
                    Flow::Done
                }
                Err(flow) => flow,
            };
        }
        match ctx.attempt(path, "cannot delete", |_| remove_non_dir(path, &meta)) {
            Ok(()) => {
                ctx.progress.files_done += 1;
                if meta.is_file() {
                    ctx.progress.bytes_done += meta.len();
                }
                ctx.tick();
                Flow::Done
            }
            Err(flow) => flow,
        }
    }
}
