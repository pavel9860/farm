//! Extracting archive entries, or downloading files from an SFTP host,
//! to a local folder.
//!
//! Entries are written like copied files: through a hidden temporary file
//! renamed into place without replacing anything unasked, so a cancelled
//! or failed extraction leaves no partial file. Destination paths are
//! built only from normalized entry names, parent folders are created
//! without ever passing through a symbolic link, and links are created
//! last and only when their target stays inside the destination. Limit
//! violations (a likely archive bomb) stop the whole job.
// `filetime` marks these deprecated in favour of newer std calls; the std
// calls need a newer toolchain than the supported minimum.
#![allow(deprecated)]

use super::staging::{TempFile, make_symlink, rename_no_clobber};
use super::worker::{Ctx, Flow, Resolved, SourceInfo};
use crate::panel::normalize_lexically;
use crate::vfs::{
    Backend, Location, VPath, Vfs, VfsEntry, VfsKind, is_cancelled, is_limit_error, limit_error,
};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;

/// One entry to extract.
struct Item {
    inner: VPath,
    entry: VfsEntry,
    target: PathBuf,
    /// Shown in progress, conflicts and errors.
    shown: PathBuf,
}

struct Extraction<'a> {
    backend: Arc<dyn Backend>,
    vfs: &'a Vfs,
    /// No file is written outside this folder.
    root: PathBuf,
    written: u64,
    buf: Vec<u8>,
}

/// Runs an extraction job.
pub(crate) fn run(ctx: &mut Ctx, vfs: &Vfs, sources: &[Location], dest: &Path) {
    let Some(first) = sources.first() else {
        return;
    };
    if first.backend_path().is_none() {
        return ctx.refuse(&first.shown(), "not inside an archive or on a host".into());
    }
    if sources.iter().any(|s| !s.same_backend(first)) {
        return ctx.refuse(
            &first.shown(),
            "the items are not all in the same archive or on the same host".into(),
        );
    }
    let cancel = Arc::clone(ctx.cancel_flag());
    let (origin, opened) = match first {
        Location::Archive { archive, .. } => (archive.shown(), vfs.backend(archive, &cancel)),
        Location::Sftp { host, .. } => (
            PathBuf::from(format!("sftp://{host}")),
            vfs.sftp_backend(host).map(|b| b as Arc<dyn Backend>),
        ),
        Location::Local(p) => (p.clone(), Err(io::Error::other("not a backend location"))),
    };
    let backend = match opened {
        Ok(b) => b,
        Err(e) => {
            if !ctx.cancelled() {
                ctx.refuse(&origin, format!("cannot open the source: {e}"));
            }
            return;
        }
    };
    let into_dir = sources.len() > 1
        || dest
            .as_os_str()
            .to_string_lossy()
            .ends_with(['/', MAIN_SEPARATOR])
        || dest.is_dir()
        || sources
            .iter()
            .any(|s| s.backend_path().is_some_and(VPath::is_root));
    let root = if into_dir {
        dest.to_path_buf()
    } else {
        dest.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    let root = normalize_lexically(&root);
    let limits = vfs.limits();
    let Some(items) = plan(ctx, &*backend, sources, dest, into_dir, limits.max_entries) else {
        return;
    };
    if ctx.progress.bytes_total > limits.max_total {
        return ctx.refuse(
            &origin,
            limit_error(format!(
                "the items would take {} on disk, more than the {} limit (possible archive bomb)",
                crate::view::format_size(ctx.progress.bytes_total),
                crate::view::format_size(limits.max_total)
            ))
            .to_string(),
        );
    }
    ctx.start_running();
    if ctx
        .attempt(&root, "cannot create folder", |_| fs::create_dir_all(&root))
        .is_err()
    {
        return;
    }
    let mut ex = Extraction {
        backend,
        vfs,
        root,
        written: 0,
        buf: vec![0; 1 << 20],
    };
    if ex.files(ctx, &items) == Flow::Stop {
        return;
    }
    for item in &items {
        if ctx.cancelled() {
            return;
        }
        match &item.entry.kind {
            VfsKind::Dir => {
                let _ = ctx.attempt(&item.shown, "cannot create folder", |_| {
                    ex.ensure_dir(&item.target)
                });
            }
            VfsKind::Symlink { target } => {
                if ex.link(ctx, item, target) == Flow::Stop {
                    return;
                }
            }
            VfsKind::Other => ctx.record_skip(
                &item.shown,
                "not extracted: a special entry (device, pipe or hard link)".into(),
            ),
            VfsKind::File => {}
        }
    }
}

/// Lists the entries below each source with their destinations and
/// counts the work (a host's listings stop when the job is cancelled and
/// after `max_entries`). `None` if the job ended.
fn plan(
    ctx: &mut Ctx,
    backend: &dyn Backend,
    sources: &[Location],
    dest: &Path,
    into_dir: bool,
    max_entries: usize,
) -> Option<Vec<Item>> {
    let cancel = Arc::clone(ctx.cancel_flag());
    let mut items = Vec::new();
    for src in sources {
        let Some(inner) = src.backend_path() else {
            continue;
        };
        let top = if inner.is_root() {
            dest.to_path_buf()
        } else if into_dir {
            dest.join(inner.file_name().unwrap_or_default())
        } else {
            dest.to_path_buf()
        };
        let walked = ctx.attempt(&src.shown(), "cannot read", |_| match backend.as_sftp() {
            Some(remote) => remote.walk_c(inner, max_entries, &cancel),
            None => backend.walk(inner),
        });
        let walked = match walked {
            Ok(w) => w,
            Err(Flow::Stop) => return None,
            Err(_) => continue,
        };
        for (path, entry) in walked {
            let Some(rel) = path.strip_prefix(inner) else {
                continue;
            };
            let mut target = top.clone();
            target.extend(rel.components());
            if entry.is_dir() && rel.is_root() && inner.is_root() {
                continue;
            }
            if !entry.is_dir() {
                ctx.progress.files_total += 1;
                ctx.progress.bytes_total += entry.size;
            }
            let shown = match src {
                Location::Archive { archive, .. } => {
                    let mut p = archive.display_path();
                    p.extend(path.components());
                    p
                }
                other => other.with_backend_path(path.clone()).shown(),
            };
            items.push(Item {
                inner: path,
                entry,
                target,
                shown,
            });
        }
        if ctx.cancelled() {
            return None;
        }
        ctx.tick();
    }
    Some(items)
}

/// Whether the failure stops the job without asking: a limit violation
/// or a cancellation. Records it.
fn fatal(ctx: &mut Ctx, shown: &Path, err: &io::Error) -> bool {
    if is_cancelled(err) || ctx.cancelled() {
        ctx.stop_job();
        return true;
    }
    if is_limit_error(err) {
        ctx.refuse(shown, err.to_string());
        ctx.stop_job();
        return true;
    }
    false
}

impl Extraction<'_> {
    /// Extracts every file, in the order the backend reads them best.
    fn files(&mut self, ctx: &mut Ctx, items: &[Item]) -> Flow {
        let by_path: HashMap<&VPath, &Item> = items
            .iter()
            .filter(|i| i.entry.kind == VfsKind::File)
            .map(|i| (&i.inner, i))
            .collect();
        if by_path.is_empty() {
            return Flow::Done;
        }
        let mut order: Vec<VPath> = items
            .iter()
            .filter(|i| i.entry.kind == VfsKind::File)
            .map(|i| i.inner.clone())
            .collect();
        order.dedup();
        let mut outcome = Flow::Done;
        let backend = Arc::clone(&self.backend);
        if let Some(remote) = backend.as_sftp() {
            let cancel = Arc::clone(ctx.cancel_flag());
            for path in &order {
                let Some(item) = by_path.get(path) else {
                    continue;
                };
                let flow = match remote.open_c(path, Arc::clone(&cancel)) {
                    Ok(mut r) => self.file(ctx, item, Ok(&mut r)),
                    Err(e) => self.file(ctx, item, Err(e)),
                };
                if flow == Flow::Stop || ctx.cancelled() {
                    return Flow::Stop;
                }
            }
            return Flow::Done;
        }
        let pass = backend.read_many(&order, &mut |path, data| {
            let Some(item) = by_path.get(path) else {
                return true;
            };
            let flow = self.file(ctx, item, data);
            if flow == Flow::Stop || ctx.cancelled() {
                outcome = Flow::Stop;
                return false;
            }
            true
        });
        if let Err(e) = pass
            && outcome != Flow::Stop
        {
            let shown = self.root.clone();
            if !fatal(ctx, &shown, &e) {
                ctx.refuse(&shown, format!("cannot read the source: {e}"));
            }
            return Flow::Stop;
        }
        outcome
    }

    /// Extracts one file from `data`, reopening the entry on retry.
    fn file(&mut self, ctx: &mut Ctx, item: &Item, data: io::Result<&mut dyn Read>) -> Flow {
        ctx.progress.current = Some(item.shown.clone());
        let (mut first, mut pending) = match data {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e)),
        };
        let result = ctx.attempt(&item.shown, "cannot extract", |ctx| {
            if let Some(e) = pending.take() {
                return Err(e);
            }
            let outcome = match first.take() {
                Some(r) => self.place(ctx, item, r),
                None => {
                    let mut r = self.backend.open(&item.inner)?;
                    self.place(ctx, item, &mut *r)
                }
            };
            match outcome {
                Err(e) if fatal(ctx, &item.shown, &e) => Ok(Flow::Stop),
                other => other,
            }
        });
        match result {
            Ok(flow) | Err(flow) => flow,
        }
    }

    /// Writes one file to its target through a temporary file.
    fn place(&mut self, ctx: &mut Ctx, item: &Item, data: &mut dyn Read) -> io::Result<Flow> {
        let dir = item.target.parent().unwrap_or(&self.root).to_path_buf();
        self.ensure_dir(&dir)?;
        let info = SourceInfo {
            size: item.entry.size,
            modified: item.entry.modified,
        };
        let (target, overwrite) = match fs::symlink_metadata(&item.target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (item.target.clone(), false),
            Err(e) => return Err(e),
            Ok(m) if m.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is a folder", item.target.display()),
                ));
            }
            Ok(m) => match ctx.resolve_conflict_with(&item.shown, info, &item.target, &m)? {
                Resolved::Write(t, o) => (t, o),
                Resolved::Skip => {
                    ctx.count_skip();
                    return Ok(Flow::Skipped);
                }
                Resolved::Stop => return Ok(Flow::Stop),
            },
        };
        let mut tmp = TempFile::in_dir(&dir);
        let mut out = tmp.create()?;
        let limit = self.vfs.limits().max_total;
        let mut copied = 0u64;
        let streamed = loop {
            if ctx.cancelled() {
                break Ok(Flow::Stop);
            }
            let n = match data.read(&mut self.buf) {
                Ok(0) => break Ok(Flow::Done),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            };
            if self.written + copied + n as u64 > limit {
                break Err(limit_error(format!(
                    "the extracted data is larger than the {} limit (possible archive bomb)",
                    crate::view::format_size(limit)
                )));
            }
            if let Err(e) = out.write_all(&self.buf[..n]) {
                break Err(e);
            }
            copied += n as u64;
            ctx.progress.bytes_done += n as u64;
            ctx.tick();
        };
        if !matches!(streamed, Ok(Flow::Done)) {
            ctx.progress.bytes_done -= copied;
            return streamed;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = item.entry.mode.unwrap_or(0o644) & 0o777;
            let _ = out.set_permissions(fs::Permissions::from_mode(mode));
        }
        if let Some(mtime) = item.entry.modified {
            let t = filetime::FileTime::from_system_time(mtime);
            let _ = filetime::set_file_handle_times(&out, Some(t), Some(t));
        }
        drop(out);
        if let Err(e) = tmp.persist(&target, overwrite) {
            ctx.progress.bytes_done -= copied;
            return Err(e);
        }
        self.written += copied;
        ctx.progress.files_done += 1;
        ctx.tick();
        Ok(Flow::Done)
    }

    /// Creates `dir` and its missing parents below the root, refusing to
    /// pass through anything that is not a real folder (a symbolic link
    /// could lead outside the destination).
    fn ensure_dir(&self, dir: &Path) -> io::Result<()> {
        let rel = dir.strip_prefix(&self.root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is outside the destination", dir.display()),
            )
        })?;
        let mut at = self.root.clone();
        for comp in rel.components() {
            let Component::Normal(name) = comp else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid path component",
                ));
            };
            at.push(name);
            match fs::symlink_metadata(&at) {
                Ok(m) if m.is_dir() => {}
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!(
                            "{} is a symbolic link; not extracting through it",
                            at.display()
                        ),
                    ));
                }
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("{} exists and is not a folder", at.display()),
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&at) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && at.is_dir() => {}
                    Err(e) => return Err(e),
                },
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Creates a symbolic link whose target stays inside the root.
    fn link(&mut self, ctx: &mut Ctx, item: &Item, target: &str) -> Flow {
        let parent = item.target.parent().unwrap_or(&self.root);
        let escapes = target.is_empty()
            || Path::new(target).is_absolute()
            || target.starts_with(['/', '\\'])
            || target.contains('\0')
            || climbs_after_descending(target)
            || !normalize_lexically(&parent.join(target.replace('\\', "/")))
                .starts_with(&self.root);
        if escapes {
            ctx.record_skip(
                &item.shown,
                format!("not extracted: the link target {target} leads outside the destination"),
            );
            return Flow::Skipped;
        }
        ctx.progress.current = Some(item.shown.clone());
        let result = ctx.attempt(&item.shown, "cannot create link", |ctx| {
            let dir = item.target.parent().unwrap_or(&self.root).to_path_buf();
            self.ensure_dir(&dir)?;
            let overwrite = match fs::symlink_metadata(&item.target) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(e) => return Err(e),
                Ok(m) if m.is_dir() => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("{} exists and is a folder", item.target.display()),
                    ));
                }
                Ok(m) => {
                    let info = SourceInfo {
                        size: 0,
                        modified: item.entry.modified,
                    };
                    match ctx.resolve_conflict_with(&item.shown, info, &item.target, &m)? {
                        Resolved::Write(t, o) if t == item.target => o,
                        Resolved::Write(t, _) => {
                            make_link_at(target, &t)?;
                            ctx.progress.files_done += 1;
                            return Ok(Flow::Done);
                        }
                        Resolved::Skip => {
                            ctx.count_skip();
                            return Ok(Flow::Skipped);
                        }
                        Resolved::Stop => return Ok(Flow::Stop),
                    }
                }
            };
            let mut tmp = TempFile::in_dir(&dir);
            make_symlink(Path::new(target), &item.target, &tmp.path)?;
            tmp.armed = true;
            tmp.persist(&item.target, overwrite)?;
            ctx.progress.files_done += 1;
            Ok(Flow::Done)
        });
        match result {
            Ok(flow) | Err(flow) => flow,
        }
    }
}

fn make_link_at(target: &str, at: &Path) -> io::Result<()> {
    let dir = at.parent().unwrap_or(Path::new("."));
    let mut tmp = TempFile::in_dir(dir);
    make_symlink(Path::new(target), at, &tmp.path)?;
    tmp.armed = true;
    let path = tmp.path.clone();
    rename_no_clobber(&path, at, false)?;
    tmp.armed = false;
    Ok(())
}

/// Whether a link target goes up (`..`) after going down into a named
/// entry. Such a target is resolved through whatever that entry is when
/// the link is followed, and that can be another extracted link (`y -> .`
/// makes `y/y/../..` the parent of the destination), so the lexical check
/// alone cannot vouch for it. Leading `..` components are resolved against
/// the link's own folder, which is a real folder inside the destination.
fn climbs_after_descending(target: &str) -> bool {
    let mut descended = false;
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if descended => return true,
            ".." => {}
            _ => descended = true,
        }
    }
    false
}
