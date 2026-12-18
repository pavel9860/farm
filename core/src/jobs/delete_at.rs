//! Recursive delete on unix through directory handles.
//!
//! Each directory is opened with `O_NOFOLLOW` relative to its parent's
//! handle and its entries are examined and removed relative to its own
//! handle, so swapping a directory for a symbolic link while the delete
//! runs makes the step fail instead of deleting outside the tree (the
//! CVE-2022-21658 class of races).
//!
//! A mount point (on Linux any mount root, bind mounts included; elsewhere
//! a directory on another device than its parent) is reported and left
//! alone, so mounted filesystems are never emptied.
//!
//! Every directory level between the item and the one being emptied keeps
//! one descriptor open, so a tree nested deeper than the process's
//! descriptor limit fails at that depth with an error the user can skip.

use super::worker::{Ctx, Flow};
use crate::fsat::{Dir, Kind, Stat};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// A directory whose entries are being deleted.
struct Frame {
    path: PathBuf,
    /// Its name in the parent frame's directory (or the root's parent).
    name: OsString,
    dir: Dir,
    names: std::vec::IntoIter<OsString>,
    /// Every entry below was deleted, so the directory can be removed.
    complete: bool,
}

/// Result of looking at one entry.
enum Entered {
    /// The entry was handled (or skipped, or the job must stop).
    Flow(Flow),
    /// The entry is a directory, opened and listed.
    Dir(Frame),
}

/// Deletes `root` and everything below it.
pub(crate) fn delete_item(ctx: &mut Ctx, root: &Path) -> Flow {
    let opened = ctx.attempt(root, "cannot read", |_| open_parent(root));
    let (parent, name) = match opened {
        Ok(found) => found,
        Err(flow) => return flow,
    };
    let mut stack: Vec<Frame> = match delete_entry(ctx, &parent, root, name) {
        Entered::Flow(flow) => return flow,
        Entered::Dir(frame) => vec![frame],
    };
    while let Some(top) = stack.last_mut() {
        if ctx.cancelled() {
            return Flow::Stop;
        }
        let flow = if let Some(name) = top.names.next() {
            let path = top.path.join(&name);
            match delete_entry(ctx, &top.dir, &path, name) {
                Entered::Dir(frame) => {
                    stack.push(frame);
                    Flow::Done
                }
                Entered::Flow(flow) => {
                    if flow == Flow::Skipped {
                        top.complete = false;
                    }
                    flow
                }
            }
        } else if let Some(frame) = stack.pop() {
            let flow = if frame.complete {
                let holder = stack.last().map_or(&parent, |f| &f.dir);
                match ctx.attempt(&frame.path, "cannot remove directory", |_| {
                    holder.rmdir_child(&frame.name)
                }) {
                    Ok(()) => Flow::Done,
                    Err(flow) => flow,
                }
            } else {
                Flow::Skipped
            };
            if flow == Flow::Skipped
                && let Some(up) = stack.last_mut()
            {
                up.complete = false;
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

/// Opens the directory holding `path` and returns it with the entry name.
fn open_parent(path: &Path) -> io::Result<(Dir, OsString)> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path does not end in an entry name",
        )
    })?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    Ok((Dir::open(parent)?, name.to_os_string()))
}

/// Deletes the non-directory `name` in `holder`, or opens and lists it if
/// it is a directory.
fn delete_entry(ctx: &mut Ctx, holder: &Dir, path: &Path, name: OsString) -> Entered {
    let stat = match ctx.attempt(path, "cannot read", |_| holder.stat_child(&name)) {
        Ok(stat) => stat,
        Err(flow) => return Entered::Flow(flow),
    };
    ctx.progress.current = Some(path.to_path_buf());
    if stat.kind == Kind::Dir {
        let opened = ctx.attempt(path, "cannot read directory", |_| {
            let mounted = match holder.is_mount_root_child(&name) {
                Some(root) => root,
                None => stat.dev != holder.stat()?.dev,
            };
            if mounted {
                return Err(io::Error::other(
                    "another filesystem is mounted here; it is not deleted",
                ));
            }
            let dir = open_same_dir(holder, &name, &stat)?;
            let names = dir.read_names()?;
            Ok((dir, names))
        });
        return match opened {
            Ok((dir, names)) => Entered::Dir(Frame {
                path: path.to_path_buf(),
                name,
                dir,
                names: names.into_iter(),
                complete: true,
            }),
            Err(flow) => Entered::Flow(flow),
        };
    }
    Entered::Flow(
        match ctx.attempt(path, "cannot delete", |_| holder.unlink_child(&name)) {
            Ok(()) => {
                ctx.progress.files_done += 1;
                if stat.kind == Kind::File {
                    ctx.progress.bytes_done += stat.size;
                }
                ctx.tick();
                Flow::Done
            }
            Err(flow) => flow,
        },
    )
}

/// Opens the subdirectory `name` and checks that it is the directory that
/// was examined, not something put in its place since.
fn open_same_dir(holder: &Dir, name: &OsString, seen: &Stat) -> io::Result<Dir> {
    let dir = holder.open_child(name)?;
    let now = dir.stat()?;
    if (now.dev, now.ino) != (seen.dev, seen.ino) {
        return Err(io::Error::other(
            "the directory was replaced while deleting",
        ));
    }
    Ok(dir)
}
