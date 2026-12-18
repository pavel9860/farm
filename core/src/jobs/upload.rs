//! Uploading to an SFTP host.
//!
//! Each file is written to a hidden temporary name in the target folder
//! (`.farm-part-*`, created exclusively, mode 0600), gets its time and
//! permissions, then is renamed into place: without replacing anything
//! unless the conflict answer says to (then with the posix-rename
//! extension when offered, else by removing the old file first). A
//! cancelled or failed upload removes its temporary file, so no partial
//! file ever appears under the final name. Symbolic links and special
//! files are not uploaded (recorded as skipped); local links are never
//! followed.

use super::remote::{connection, shown};
use super::staging::open_no_follow;
use super::worker::{Ctx, Decision, Flow, SourceInfo};
use crate::vfs::{Location, SftpBackend, SftpHost, VPath, Vfs, VfsEntry, is_cancelled};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const CHUNK: usize = 1 << 20;

/// One local item to upload.
struct Item {
    local: PathBuf,
    remote: VPath,
    meta: fs::Metadata,
}

/// The remote name for a local file name; `None` if it cannot be one.
fn remote_name(name: &OsStr) -> Option<String> {
    name.to_str().map(str::to_owned)
}

/// Uploads local `sources` to the SFTP folder (or new name) `dest`.
pub(crate) fn run(ctx: &mut Ctx, vfs: &Vfs, sources: &[PathBuf], dest: &Location) {
    let Some((host, dest_path)) = dest.sftp() else {
        return ctx.refuse(&dest.shown(), "not an SFTP location".into());
    };
    let Some(sftp) = connection(ctx, vfs, host) else {
        return;
    };
    let cancel = Arc::clone(ctx.cancel_flag());
    let dest_entry = match sftp.stat_c(dest_path, &cancel) {
        Ok(e) => Some(e),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            if !ctx.cancelled() {
                ctx.refuse(
                    &shown(host, dest_path),
                    format!("cannot read the destination: {e}"),
                );
            }
            return;
        }
    };
    let into_dir = sources.len() > 1 || dest_entry.as_ref().is_some_and(VfsEntry::is_dir);
    if dest_entry.as_ref().is_some_and(|e| !e.is_dir()) && sources.len() > 1 {
        return ctx.refuse(
            &shown(host, dest_path),
            "the destination exists and is not a folder".into(),
        );
    }
    let mut items = Vec::new();
    for src in sources {
        let top = if into_dir {
            let Some(name) = src.file_name().and_then(remote_name) else {
                ctx.record_skip(src, "the name cannot be used on the host".into());
                continue;
            };
            match dest_path.join(&name) {
                Some(p) => p,
                None => {
                    ctx.record_skip(src, "the name cannot be used on the host".into());
                    continue;
                }
            }
        } else {
            dest_path.clone()
        };
        if scan(ctx, src, top, &mut items) == Flow::Stop {
            return;
        }
    }
    ctx.start_running();
    if into_dir && dest_entry.is_none() {
        let target = shown(host, dest_path);
        if ctx
            .attempt(&target, "cannot create folder", |_| {
                sftp.mkdir_c(dest_path, &cancel)
            })
            .is_err()
        {
            return;
        }
    }
    let up = Uploader { sftp: &sftp, host };
    for item in &items {
        if ctx.cancelled() {
            return;
        }
        ctx.progress.current = Some(item.local.clone());
        let ft = item.meta.file_type();
        let flow = if ft.is_dir() {
            up.dir(ctx, item)
        } else if ft.is_file() {
            up.file(ctx, item)
        } else {
            ctx.record_skip(
                &item.local,
                if ft.is_symlink() {
                    "not uploaded: symbolic links are not copied to the host".into()
                } else {
                    "not uploaded: a special file".into()
                },
            );
            Flow::Skipped
        };
        if flow == Flow::Stop {
            return;
        }
    }
    sftp.invalidate(dest_path);
}

/// Lists `src` and everything below it (parents first, links not
/// followed) with its remote path, counting the work.
fn scan(ctx: &mut Ctx, src: &Path, top: VPath, items: &mut Vec<Item>) -> Flow {
    let mut stack = vec![(src.to_path_buf(), top)];
    while let Some((local, remote)) = stack.pop() {
        if ctx.cancelled() {
            return Flow::Stop;
        }
        let meta = match ctx.attempt(&local, "cannot read", |_| fs::symlink_metadata(&local)) {
            Ok(m) => m,
            Err(Flow::Stop) => return Flow::Stop,
            Err(_) => continue,
        };
        if meta.is_dir() {
            let children = match ctx.attempt(&local, "cannot read folder", |_| {
                fs::read_dir(&local)?.collect::<io::Result<Vec<_>>>()
            }) {
                Ok(c) => c,
                Err(Flow::Stop) => return Flow::Stop,
                Err(_) => continue,
            };
            let mut kids: Vec<(PathBuf, VPath)> = Vec::new();
            for child in children {
                let name = child.file_name();
                match remote_name(&name).and_then(|n| remote.join(&n)) {
                    Some(r) => kids.push((child.path(), r)),
                    None => {
                        ctx.record_skip(&child.path(), "the name cannot be used on the host".into())
                    }
                }
            }
            kids.sort();
            stack.extend(kids.into_iter().rev());
        } else {
            ctx.progress.files_total += 1;
            if meta.is_file() {
                ctx.progress.bytes_total += meta.len();
            }
        }
        items.push(Item {
            local,
            remote,
            meta,
        });
        ctx.tick();
    }
    Flow::Done
}

struct Uploader<'a> {
    sftp: &'a SftpBackend,
    host: &'a SftpHost,
}

impl Uploader<'_> {
    fn dir(&self, ctx: &mut Ctx, item: &Item) -> Flow {
        let cancel = Arc::clone(ctx.cancel_flag());
        let target = shown(self.host, &item.remote);
        let r = ctx.attempt(&item.local, "cannot create folder", |_| {
            match self.sftp.exists_c(&item.remote, &cancel)? {
                Some(e) if e.is_dir() => Ok(()),
                Some(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a folder", target.display()),
                )),
                None => self.sftp.mkdir_c(&item.remote, &cancel),
            }
        });
        match r {
            Ok(()) => Flow::Done,
            Err(f) => f,
        }
    }

    fn file(&self, ctx: &mut Ctx, item: &Item) -> Flow {
        let r = ctx.attempt(&item.local, "cannot upload", |ctx| self.place(ctx, item));
        match r {
            Ok(f) | Err(f) => f,
        }
    }

    /// A free `name (n).ext` next to `path` on the host.
    fn free_name(&self, path: &VPath, cancel: &AtomicBool) -> io::Result<VPath> {
        let parent = path.parent().unwrap_or_default();
        let name = OsStr::new(path.file_name().unwrap_or("file"));
        for n in 1..10_000 {
            let candidate = crate::fileops::numbered_name(name, n);
            let Some(p) = candidate.to_str().and_then(|c| parent.join(c)) else {
                break;
            };
            if self.sftp.exists_c(&p, cancel)?.is_none() {
                return Ok(p);
            }
        }
        Err(io::Error::other("no free numbered name"))
    }

    fn place(&self, ctx: &mut Ctx, item: &Item) -> io::Result<Flow> {
        let cancel = Arc::clone(ctx.cancel_flag());
        let target_shown = shown(self.host, &item.remote);
        let info = SourceInfo {
            size: item.meta.len(),
            modified: item.meta.modified().ok(),
        };
        let (target, replace) = match self.sftp.exists_c(&item.remote, &cancel)? {
            None => (item.remote.clone(), false),
            Some(e) if e.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is a folder", target_shown.display()),
                ));
            }
            Some(e) => {
                let dest_info = SourceInfo {
                    size: e.size,
                    modified: e.modified,
                };
                match ctx.decide_conflict(&item.local, info, &target_shown, dest_info) {
                    Decision::Overwrite => (item.remote.clone(), true),
                    Decision::RenameNew => (self.free_name(&item.remote, &cancel)?, false),
                    Decision::Skip => {
                        ctx.count_skip();
                        return Ok(Flow::Skipped);
                    }
                    Decision::Stop => return Ok(Flow::Stop),
                }
            }
        };
        let dir = target.parent().unwrap_or_default();
        let mut local = open_no_follow(&item.local)?;
        let (tmp, mut writer) = self.sftp.create_temp_c(&dir, Arc::clone(&cancel))?;
        let mut buf = vec![0u8; CHUNK];
        let mut sent = 0u64;
        let streamed: io::Result<Flow> = loop {
            if ctx.cancelled() {
                break Ok(Flow::Stop);
            }
            let n = match local.read(&mut buf) {
                Ok(0) => break Ok(Flow::Done),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            };
            if let Err(e) = writer.write_all(&buf[..n]) {
                break Err(e);
            }
            sent += n as u64;
            ctx.progress.bytes_done += n as u64;
            ctx.tick();
        };
        let finished = match streamed {
            Ok(Flow::Done) => writer.finish().map(|()| Flow::Done),
            other => {
                drop(writer);
                other
            }
        };
        let done = finished.and_then(|flow| {
            if flow != Flow::Done {
                return Ok(flow);
            }
            let mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    Some(item.meta.permissions().mode() & 0o777)
                }
                #[cfg(not(unix))]
                {
                    None
                }
            };
            let _ = self.sftp.set_attrs_c(&tmp, info.modified, mode, &cancel);
            if replace {
                self.sftp.rename_replace_c(&tmp, &target, &cancel)?;
            } else {
                self.sftp
                    .rename_noreplace_c(&tmp, &target, &cancel)
                    .map_err(|e| {
                        if e.kind() == io::ErrorKind::AlreadyExists {
                            io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                format!(
                                    "{} appeared during the upload",
                                    shown(self.host, &target).display()
                                ),
                            )
                        } else {
                            e
                        }
                    })?;
            }
            Ok(Flow::Done)
        });
        match done {
            Ok(Flow::Done) => {
                ctx.progress.files_done += 1;
                ctx.tick();
                Ok(Flow::Done)
            }
            other => {
                ctx.progress.bytes_done -= sent;
                // The job's flag may be set; clean up regardless.
                let _ = self.sftp.remove_file_c(&tmp, &AtomicBool::new(false));
                match other {
                    Err(e) if is_cancelled(&e) => Ok(Flow::Stop),
                    other => other,
                }
            }
        }
    }
}
