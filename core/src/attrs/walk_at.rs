//! [`apply`](super::apply) on unix, through directory handles: every
//! entry is changed relative to its open parent directory and never
//! through a symbolic link, so a directory swapped for a link while the
//! walk runs cannot redirect the change outside the tree.

use super::{AttrChange, AttrReport, MODE_BITS};
use crate::fsat::{Dir, Kind, Stat};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A directory whose entries are being changed.
struct Frame {
    path: PathBuf,
    dir: Dir,
    names: std::vec::IntoIter<OsString>,
}

/// See [`super::apply`].
pub(super) fn apply(
    paths: &[PathBuf],
    change: &AttrChange,
    recursive: bool,
    cancel: &AtomicBool,
) -> io::Result<AttrReport> {
    let mut report = AttrReport::default();
    for root in paths {
        let (parent, name) = match open_parent(root) {
            Ok(found) => found,
            Err(e) => {
                report.errors.push((root.clone(), e.to_string()));
                continue;
            }
        };
        let mut stack: Vec<Frame> = Vec::new();
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        entry(
            &parent,
            root,
            name,
            change,
            recursive,
            &mut report,
            &mut stack,
        );
        while let Some(top) = stack.last_mut() {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let Some(name) = top.names.next() else {
                stack.pop();
                continue;
            };
            let path = top.path.join(&name);
            let mut pushed = Vec::new();
            entry(
                &top.dir,
                &path,
                name,
                change,
                recursive,
                &mut report,
                &mut pushed,
            );
            stack.extend(pushed);
        }
    }
    Ok(report)
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

/// Changes the entry `name` of `holder`; with `recursive`, pushes a frame
/// for a directory.
fn entry(
    holder: &Dir,
    path: &Path,
    name: OsString,
    change: &AttrChange,
    recursive: bool,
    report: &mut AttrReport,
    stack: &mut Vec<Frame>,
) {
    let stat = match holder.stat_child(&name) {
        Ok(stat) => stat,
        Err(e) => return report.errors.push((path.to_path_buf(), e.to_string())),
    };
    let descend = recursive && stat.kind == Kind::Dir;
    // List first: the change may remove our permission to read it.
    let listed = descend.then(|| list(holder, &name, &stat));
    match apply_one(holder, &name, &stat, change) {
        Ok(()) => report.changed += 1,
        Err(e) => report.errors.push((path.to_path_buf(), e.to_string())),
    }
    let Some(listed) = listed else {
        return;
    };
    match listed.or_else(|_| list(holder, &name, &stat)) {
        Ok((dir, names)) => stack.push(Frame {
            path: path.to_path_buf(),
            dir,
            names: names.into_iter(),
        }),
        Err(e) => report.errors.push((path.to_path_buf(), e.to_string())),
    }
}

/// Opens the subdirectory `name`, checks that it is the directory that
/// was examined, and lists it.
fn list(holder: &Dir, name: &OsString, seen: &Stat) -> io::Result<(Dir, Vec<OsString>)> {
    let dir = holder.open_child(name)?;
    let now = dir.stat()?;
    if (now.dev, now.ino) != (seen.dev, seen.ino) {
        return Err(io::Error::other(
            "the directory was replaced while changing it",
        ));
    }
    let names = dir.read_names()?;
    Ok((dir, names))
}

fn apply_one(holder: &Dir, name: &OsString, stat: &Stat, change: &AttrChange) -> io::Result<()> {
    let uid = change.uid.filter(|&u| u != stat.uid);
    let gid = change.gid.filter(|&g| g != stat.gid);
    if uid.is_some() || gid.is_some() {
        holder.chown_child(name, uid, gid)?;
    }
    if !stat.is_symlink() && (change.set | change.clear) != 0 {
        // Re-read: changing the owner may have cleared setuid/setgid.
        let now = holder.stat_child(name)?;
        if (now.dev, now.ino) != (stat.dev, stat.ino) {
            return Err(io::Error::other("the entry was replaced while changing it"));
        }
        let mode = now.mode & MODE_BITS;
        let new = change.apply_to_mode(mode);
        if new != mode {
            holder.chmod_child(name, new)?;
        }
    }
    if let Some(mtime) = change.mtime {
        holder.set_mtime_child(name, mtime)?;
    }
    Ok(())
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
