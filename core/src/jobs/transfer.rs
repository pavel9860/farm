//! Copy and move: an iterative tree walk that merges into existing
//! directories, streams file data through hidden temporary files, and
//! falls back from rename to copy-then-delete across devices.
// `filetime` marks these deprecated in favour of newer std calls; the std
// calls need a newer toolchain than the supported minimum.
#![allow(deprecated)]

use super::plan::{self, Totals, read_names};
use super::staging::{TempFile, is_cross_device, make_symlink, rename_no_clobber};
use super::worker::{Ctx, Flow, Resolved};
use crate::undo::UndoOp;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Size of one read/write; also the cancellation granularity.
const CHUNK: usize = 1 << 20;

/// Runs a copy (`is_move == false`) or move job.
pub(crate) fn run(ctx: &mut Ctx, sources: &[PathBuf], dest: &Path, is_move: bool) {
    if sources.is_empty() {
        return;
    }
    let plan = match plan::plan(sources, dest, is_move) {
        Ok(plan) => plan,
        Err((path, reason)) => return ctx.refuse(&path, reason),
    };
    let roots = plan.items.iter().map(|(src, _)| src.as_path());
    let Some(subtrees) = plan::scan(ctx, roots, is_move) else {
        return;
    };
    ctx.start_running();
    if let Some(dir) = &plan.create_dir
        && ctx
            .attempt(dir, "cannot create directory", |_| fs::create_dir_all(dir))
            .is_err()
    {
        return;
    }
    let mut transfer = Transfer::new(is_move, subtrees);
    for (src, target) in &plan.items {
        if transfer.item(ctx, src, target) == Flow::Stop {
            return;
        }
    }
}

/// A source directory being walked.
struct Frame {
    src: PathBuf,
    dst: PathBuf,
    names: std::vec::IntoIter<OsString>,
    meta: Metadata,
    /// The destination directory was created by this job.
    created: bool,
    /// Everything below was transferred (a moved source may be removed).
    complete: bool,
    /// Length of [`Ctx::undo`] before this directory was entered.
    undo_mark: usize,
}

enum DirStep {
    Renamed,
    Created,
    Merge,
}

enum Placed {
    Flow(Flow),
    /// Copied to this path as part of a cross-device move; the source
    /// remains.
    CopiedForMove(PathBuf),
}

/// Copies or moves items one at a time. A move records the steps that
/// reverse it in [`Ctx::undo`].
pub(crate) struct Transfer {
    is_move: bool,
    subtrees: HashMap<PathBuf, Totals>,
    buf: Vec<u8>,
}

impl Transfer {
    /// `subtrees` holds the scanned totals of source directories, used
    /// for progress when a directory is moved by one rename.
    pub(crate) fn new(is_move: bool, subtrees: HashMap<PathBuf, Totals>) -> Transfer {
        Transfer {
            is_move,
            subtrees,
            buf: vec![0; CHUNK],
        }
    }

    /// Transfers `src` to exactly `dst`. Returns `Done` only if
    /// everything was transferred, `Skipped` if anything was left behind.
    pub(crate) fn item(&mut self, ctx: &mut Ctx, src: &Path, dst: &Path) -> Flow {
        let mut stack: Vec<Frame> = Vec::new();
        let first = self.entry(ctx, src, dst, &mut stack);
        if first != Flow::Done || stack.is_empty() {
            return first;
        }
        let mut outcome = Flow::Done;
        while let Some(top) = stack.last_mut() {
            if ctx.cancelled() {
                return Flow::Stop;
            }
            if let Some(name) = top.names.next() {
                let (s, d) = (top.src.join(&name), top.dst.join(&name));
                let parent = stack.len() - 1;
                match self.entry(ctx, &s, &d, &mut stack) {
                    Flow::Stop => return Flow::Stop,
                    Flow::Skipped => stack[parent].complete = false,
                    Flow::Done => {}
                }
            } else if let Some(frame) = stack.pop() {
                match self.finish_dir(ctx, frame) {
                    Flow::Stop => return Flow::Stop,
                    Flow::Skipped => match stack.last_mut() {
                        Some(parent) => parent.complete = false,
                        None => outcome = Flow::Skipped,
                    },
                    Flow::Done => {}
                }
            }
        }
        outcome
    }

    /// Transfers a non-directory, or starts a directory by pushing a
    /// frame (returning `Done`; completion is decided when it is popped).
    fn entry(&mut self, ctx: &mut Ctx, src: &Path, dst: &Path, stack: &mut Vec<Frame>) -> Flow {
        let meta = match ctx.attempt(src, "cannot read source", |_| fs::symlink_metadata(src)) {
            Ok(meta) => meta,
            Err(flow) => return flow,
        };
        ctx.progress.current = Some(src.to_path_buf());
        if meta.is_dir() {
            self.enter_dir(ctx, src, dst, meta, stack)
        } else {
            self.leaf(ctx, src, &meta, dst)
        }
    }

    fn enter_dir(
        &mut self,
        ctx: &mut Ctx,
        src: &Path,
        dst: &Path,
        meta: Metadata,
        stack: &mut Vec<Frame>,
    ) -> Flow {
        let is_move = self.is_move;
        let what = if is_move {
            "cannot move directory"
        } else {
            "cannot copy directory"
        };
        let step = ctx.attempt(src, what, |_| match fs::symlink_metadata(dst) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if is_move {
                    match rename_no_clobber(src, dst, false) {
                        Ok(()) => return Ok(DirStep::Renamed),
                        Err(e) if !is_cross_device(&e) => return Err(e),
                        Err(_) => {}
                    }
                }
                fs::create_dir(dst).map(|()| DirStep::Created)
            }
            Err(e) => Err(e),
            Ok(dmeta) if is_dir_following(dst, &dmeta) => Ok(DirStep::Merge),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a directory", dst.display()),
            )),
        });
        let undo_mark = ctx.undo.len();
        let created = match step {
            Err(flow) => return flow,
            Ok(DirStep::Renamed) => {
                ctx.undo.push(UndoOp::Moved {
                    from: src.to_path_buf(),
                    to: dst.to_path_buf(),
                });
                let totals = self.subtrees.get(src).copied().unwrap_or_default();
                ctx.progress.files_done += totals.files;
                ctx.progress.bytes_done += totals.bytes;
                ctx.tick();
                return Flow::Done;
            }
            Ok(DirStep::Created) => {
                if is_move {
                    ctx.undo.push(UndoOp::Created {
                        path: dst.to_path_buf(),
                    });
                }
                true
            }
            Ok(DirStep::Merge) => false,
        };
        let names = match ctx.attempt(src, "cannot read directory", |_| read_names(src)) {
            Ok(names) => names,
            Err(flow) => return flow,
        };
        stack.push(Frame {
            src: src.to_path_buf(),
            dst: dst.to_path_buf(),
            names: names.into_iter(),
            meta,
            created,
            complete: true,
            undo_mark,
        });
        Flow::Done
    }

    fn finish_dir(&mut self, ctx: &mut Ctx, frame: Frame) -> Flow {
        if frame.created {
            // Best effort: some filesystems (e.g. FAT) reject these.
            let _ = fs::set_permissions(&frame.dst, frame.meta.permissions());
            let (atime, mtime) = times(&frame.meta);
            let _ = filetime::set_file_times(&frame.dst, atime, mtime);
        }
        if !frame.complete {
            return Flow::Skipped;
        }
        if !self.is_move {
            return Flow::Done;
        }
        match ctx.attempt(&frame.src, "cannot remove moved directory", |_| {
            fs::remove_dir(&frame.src)
        }) {
            Ok(()) => {
                if frame.created {
                    // The new directory holds exactly what was moved, so
                    // one step moves it all back, empty folders included.
                    ctx.undo.truncate(frame.undo_mark);
                    ctx.undo.push(UndoOp::Moved {
                        from: frame.src,
                        to: frame.dst,
                    });
                }
                Flow::Done
            }
            Err(flow) => flow,
        }
    }

    fn leaf(&mut self, ctx: &mut Ctx, src: &Path, meta: &Metadata, dst: &Path) -> Flow {
        let kind = meta.file_type();
        if !kind.is_file() && !kind.is_symlink() {
            ctx.record_skip(
                src,
                "skipped: not a regular file, directory or symbolic link".into(),
            );
            return Flow::Skipped;
        }
        let what = if self.is_move {
            "cannot move"
        } else {
            "cannot copy"
        };
        match ctx.attempt(src, what, |ctx| self.place_leaf(ctx, src, meta, dst)) {
            Err(flow) | Ok(Placed::Flow(flow)) => flow,
            Ok(Placed::CopiedForMove(target)) => {
                match ctx.attempt(src, "cannot remove moved source", |_| {
                    super::remove::remove_non_dir(src, meta)
                }) {
                    Ok(()) => {
                        ctx.undo.push(UndoOp::Moved {
                            from: src.to_path_buf(),
                            to: target,
                        });
                        Flow::Done
                    }
                    Err(flow) => flow,
                }
            }
        }
    }

    fn place_leaf(
        &mut self,
        ctx: &mut Ctx,
        src: &Path,
        meta: &Metadata,
        dst: &Path,
    ) -> io::Result<Placed> {
        // A symbolic link replaces a link to a directory like any other
        // file; only a regular file refuses to go over a directory.
        let src_is_link = meta.file_type().is_symlink();
        let (target, overwrite) = match fs::symlink_metadata(dst) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (dst.to_path_buf(), false),
            Err(e) => return Err(e),
            Ok(dmeta) if dmeta.is_dir() || (!src_is_link && is_dir_following(dst, &dmeta)) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is a directory", dst.display()),
                ));
            }
            Ok(dmeta) => match ctx.resolve_conflict(src, meta, dst, &dmeta)? {
                Resolved::Write(target, overwrite) => (target, overwrite),
                Resolved::Skip => {
                    ctx.count_skip();
                    return Ok(Placed::Flow(Flow::Skipped));
                }
                Resolved::Stop => return Ok(Placed::Flow(Flow::Stop)),
            },
        };
        if self.is_move {
            match rename_no_clobber(src, &target, overwrite) {
                Ok(()) => {
                    ctx.undo.push(UndoOp::Moved {
                        from: src.to_path_buf(),
                        to: target,
                    });
                    ctx.progress.files_done += 1;
                    if meta.is_file() {
                        ctx.progress.bytes_done += meta.len();
                    }
                    ctx.tick();
                    return Ok(Placed::Flow(Flow::Done));
                }
                Err(e) if !is_cross_device(&e) => return Err(e),
                Err(_) => {}
            }
        }
        let flow = copy_leaf(
            ctx,
            &mut self.buf,
            src,
            meta,
            &target,
            overwrite,
            self.is_move,
        )?;
        Ok(if self.is_move && flow == Flow::Done {
            Placed::CopiedForMove(target)
        } else {
            Placed::Flow(flow)
        })
    }
}

/// Copies a regular file or symbolic link to `target` via a temporary
/// file in the target's directory. Progress bytes of an unfinished copy
/// are rolled back.
fn copy_leaf(
    ctx: &mut Ctx,
    buf: &mut [u8],
    src: &Path,
    meta: &Metadata,
    target: &Path,
    overwrite: bool,
    durable: bool,
) -> io::Result<Flow> {
    let dir = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut tmp = TempFile::in_dir(dir);
    let mut copied = 0;
    if meta.file_type().is_symlink() {
        let link = fs::read_link(src)?;
        make_symlink(&link, src, &tmp.path)?;
        tmp.armed = true;
        let (atime, mtime) = times(meta);
        let _ = filetime::set_symlink_file_times(&tmp.path, atime, mtime);
    } else {
        let streamed = stream(ctx, buf, src, meta, &mut tmp, &mut copied, durable);
        if !matches!(streamed, Ok(Flow::Done)) {
            ctx.progress.bytes_done -= copied;
            return streamed;
        }
    }
    if let Err(e) = tmp.persist(target, overwrite) {
        ctx.progress.bytes_done -= copied;
        return Err(e);
    }
    ctx.progress.files_done += 1;
    ctx.tick();
    Ok(Flow::Done)
}

/// Streams `src` into the temporary file chunk by chunk, checking for
/// cancellation before each chunk. All-zero chunks become holes, so
/// sparse files stay sparse.
fn stream(
    ctx: &mut Ctx,
    buf: &mut [u8],
    src: &Path,
    meta: &Metadata,
    tmp: &mut TempFile,
    copied: &mut u64,
    durable: bool,
) -> io::Result<Flow> {
    let mut input = File::open(src)?;
    let mut out = tmp.create()?;
    loop {
        if ctx.cancelled() {
            return Ok(Flow::Stop);
        }
        let n = match input.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let chunk = &buf[..n];
        if is_zero(chunk) {
            out.seek(SeekFrom::Current(n as i64))?;
        } else {
            out.write_all(chunk)?;
        }
        *copied += n as u64;
        ctx.progress.bytes_done += n as u64;
        ctx.tick();
    }
    out.set_len(*copied)?;
    // Best effort: some filesystems (e.g. FAT) reject these.
    let _ = out.set_permissions(meta.permissions());
    let (atime, mtime) = times(meta);
    let _ = filetime::set_file_handle_times(&out, Some(atime), Some(mtime));
    // A move deletes the source next: the copy must be on disk first.
    if durable {
        out.sync_all()?;
    }
    Ok(Flow::Done)
}

/// True if every byte is zero. Comparing the slice with itself shifted by
/// one byte is a single `memcmp`, fast even in unoptimized builds.
fn is_zero(bytes: &[u8]) -> bool {
    match bytes.split_first() {
        None => true,
        Some((&first, rest)) => first == 0 && rest == &bytes[..bytes.len() - 1],
    }
}

/// True if `path` is a directory or a symbolic link to one.
fn is_dir_following(path: &Path, meta: &Metadata) -> bool {
    meta.is_dir() || (meta.file_type().is_symlink() && fs::metadata(path).is_ok_and(|m| m.is_dir()))
}

fn times(meta: &Metadata) -> (filetime::FileTime, filetime::FileTime) {
    (
        filetime::FileTime::from_last_access_time(meta),
        filetime::FileTime::from_last_modification_time(meta),
    )
}
