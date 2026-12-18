//! Jobs that change an SFTP host: delete, make folder, rename (uploads
//! are in `upload.rs`). Deleting never follows remote links: a link is
//! removed, not its target.

use super::worker::{Ctx, Flow};
use crate::vfs::{Location, SftpBackend, SftpHost, VPath, Vfs, VfsEntry};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// The connection to `host`, or `None` after recording why there is none.
pub(super) fn connection(ctx: &mut Ctx, vfs: &Vfs, host: &SftpHost) -> Option<Arc<SftpBackend>> {
    match vfs.sftp_backend(host) {
        Ok(b) => Some(b),
        Err(e) => {
            ctx.refuse(&PathBuf::from(format!("sftp://{host}")), e.to_string());
            None
        }
    }
}

/// `path` on `host` as shown in messages.
pub(super) fn shown(host: &SftpHost, path: &VPath) -> PathBuf {
    PathBuf::from(format!("sftp://{host}{path}"))
}

/// Deletes remote `paths` recursively, never following links.
pub(crate) fn delete(ctx: &mut Ctx, vfs: &Vfs, paths: &[Location]) {
    let Some((host, _)) = paths.first().and_then(Location::sftp) else {
        return;
    };
    if paths.iter().any(|p| p.sftp().map(|(h, _)| h) != Some(host)) {
        return ctx.refuse(
            &paths[0].shown(),
            "the items are not all on the same host".into(),
        );
    }
    let Some(sftp) = connection(ctx, vfs, host) else {
        return;
    };
    let cancel = Arc::clone(ctx.cancel_flag());
    let mut plan: Vec<(VPath, VfsEntry)> = Vec::new();
    for loc in paths {
        let Some((_, path)) = loc.sftp() else {
            continue;
        };
        if path.is_root() {
            ctx.refuse(&loc.shown(), "refusing to delete the root folder".into());
            continue;
        }
        let mut stack = vec![path.clone()];
        while let Some(p) = stack.pop() {
            if ctx.cancelled() {
                return;
            }
            let entry = match ctx.attempt(&shown(host, &p), "cannot read", |_| {
                sftp.lstat_c(&p, &cancel)
            }) {
                Ok(e) => e,
                Err(Flow::Stop) => return,
                Err(_) => continue,
            };
            if entry.is_dir() {
                let kids = match ctx.attempt(&shown(host, &p), "cannot read folder", |_| {
                    sftp.list_c(&p, &cancel)
                }) {
                    Ok(k) => k,
                    Err(Flow::Stop) => return,
                    Err(_) => continue,
                };
                for k in kids {
                    if let Some(c) = p.join(&k.name) {
                        stack.push(c);
                    }
                }
            } else {
                ctx.progress.files_total += 1;
                ctx.progress.bytes_total += entry.size;
            }
            plan.push((p, entry));
            ctx.tick();
        }
    }
    ctx.start_running();
    // Children were pushed after their parents: remove in reverse.
    for (path, entry) in plan.iter().rev() {
        if ctx.cancelled() {
            return;
        }
        let where_ = shown(host, path);
        ctx.progress.current = Some(where_.clone());
        let r = if entry.is_dir() {
            ctx.attempt(&where_, "cannot delete folder", |_| {
                sftp.remove_dir_c(path, &cancel)
            })
        } else {
            ctx.attempt(&where_, "cannot delete", |_| {
                sftp.remove_file_c(path, &cancel)
            })
        };
        match r {
            Ok(()) => {
                if !entry.is_dir() {
                    ctx.progress.files_done += 1;
                    ctx.progress.bytes_done += entry.size;
                }
                if let Some(parent) = path.parent() {
                    sftp.invalidate(&parent);
                }
            }
            Err(Flow::Stop) => return,
            Err(_) => {}
        }
        ctx.tick();
    }
}

/// Creates the remote folder `dir` (and its missing parents).
pub(crate) fn mkdir(ctx: &mut Ctx, vfs: &Vfs, dir: &Location) {
    let Some((host, path)) = dir.sftp() else {
        return;
    };
    let Some(sftp) = connection(ctx, vfs, host) else {
        return;
    };
    let cancel = Arc::clone(ctx.cancel_flag());
    ctx.start_running();
    let mut at = VPath::root();
    for comp in path.components() {
        let Some(next) = at.join(comp) else { return };
        at = next;
        let target = shown(host, &at);
        let last = &at == path;
        let r = ctx.attempt(&target, "cannot create folder", |_| {
            match sftp.exists_c(&at, &cancel)? {
                Some(e) if e.is_dir() && !last => Ok(()),
                Some(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", target.display()),
                )),
                None => sftp.mkdir_c(&at, &cancel),
            }
        });
        if r.is_err() {
            return;
        }
    }
    if let Some(parent) = path.parent() {
        sftp.invalidate(&parent);
    }
}

/// Renames `from` to `to` on the same host, never replacing anything.
pub(crate) fn rename(ctx: &mut Ctx, vfs: &Vfs, from: &Location, to: &Location) {
    let (Some((host, src)), Some((host2, dst))) = (from.sftp(), to.sftp()) else {
        return;
    };
    if host != host2 {
        return ctx.refuse(&from.shown(), "cannot rename across hosts".into());
    }
    let Some(sftp) = connection(ctx, vfs, host) else {
        return;
    };
    let cancel = Arc::clone(ctx.cancel_flag());
    ctx.start_running();
    ctx.progress.files_total = 1;
    if ctx
        .attempt(&from.shown(), "cannot rename", |_| {
            sftp.rename_noreplace_c(src, dst, &cancel)
        })
        .is_ok()
    {
        ctx.progress.files_done = 1;
    }
    for p in [src.parent(), dst.parent()].into_iter().flatten() {
        sftp.invalidate(&p);
    }
}
