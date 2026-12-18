//! Creating an archive from local files: written to a hidden temporary
//! file next to the destination and renamed into place only when
//! complete, never replacing an existing file.

use super::staging::{TempFile, open_no_follow};
use super::worker::{Ctx, Flow};
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The kind of archive to create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackFormat {
    /// ZIP with deflate.
    Zip,
    /// gzip-compressed tar.
    TarGz,
    /// Zstandard-compressed tar.
    TarZst,
}

impl PackFormat {
    /// Every format, in menu order.
    pub const ALL: [PackFormat; 3] = [PackFormat::Zip, PackFormat::TarGz, PackFormat::TarZst];

    /// The file-name suffix with its dot (`.tar.gz`).
    pub fn suffix(self) -> &'static str {
        match self {
            PackFormat::Zip => ".zip",
            PackFormat::TarGz => ".tar.gz",
            PackFormat::TarZst => ".tar.zst",
        }
    }

    /// The format a file name asks for by its suffix (`.zip`, `.tar.gz`,
    /// `.tgz`, `.tar.zst`, `.tzst`; any case).
    pub fn from_name(name: &str) -> Option<PackFormat> {
        let lower = name.to_lowercase();
        [
            (".zip", PackFormat::Zip),
            (".tar.gz", PackFormat::TarGz),
            (".tgz", PackFormat::TarGz),
            (".tar.zst", PackFormat::TarZst),
            (".tzst", PackFormat::TarZst),
        ]
        .into_iter()
        .find(|(s, _)| lower.len() > s.len() && lower.ends_with(s))
        .map(|(_, f)| f)
    }
}

/// One item to store: its local path, name inside the archive and
/// metadata (not following links).
struct Item {
    path: PathBuf,
    name: PathBuf,
    meta: Metadata,
}

/// Runs a create-archive job.
pub(crate) fn run(ctx: &mut Ctx, sources: &[PathBuf], dest: &Path, format: PackFormat) {
    if sources.is_empty() {
        return;
    }
    if fs::symlink_metadata(dest).is_ok() {
        return ctx.refuse(dest, "the archive file already exists".into());
    }
    for src in sources {
        if dest.starts_with(src) {
            return ctx.refuse(
                src,
                "the archive would be inside a folder being archived".into(),
            );
        }
    }
    let Some(items) = scan(ctx, sources) else {
        return;
    };
    ctx.start_running();
    let dir = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut tmp = TempFile::in_dir(dir);
    let file = match tmp.create() {
        Ok(f) => f,
        Err(e) => return ctx.refuse(dest, format!("cannot create the archive: {e}")),
    };
    let written = match format {
        PackFormat::Zip => write_zip(ctx, file, &items),
        PackFormat::TarGz => {
            let enc =
                flate2::write::GzEncoder::new(BufWriter::new(file), flate2::Compression::default());
            write_tar(ctx, enc, &items).and_then(|flow| {
                let mut out = flow.1.finish()?.into_inner().map_err(|e| e.into_error())?;
                out.flush()?;
                out.sync_all()?;
                Ok(flow.0)
            })
        }
        PackFormat::TarZst => write_tar_zst(ctx, file, &items),
    };
    match written {
        Ok(Flow::Done) => {}
        Ok(_) => return,
        Err(e) => {
            if !ctx.cancelled() {
                ctx.refuse(dest, format!("cannot write the archive: {e}"));
            }
            return;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp.path, std::fs::Permissions::from_mode(0o644));
    }
    if let Err(e) = tmp.persist(dest, false) {
        ctx.refuse(dest, format!("cannot finish the archive: {e}"));
    }
}

/// Lists everything to store, counting files and bytes. `None` when
/// cancelled.
fn scan(ctx: &mut Ctx, sources: &[PathBuf]) -> Option<Vec<Item>> {
    let mut items = Vec::new();
    let mut stack: Vec<(PathBuf, PathBuf)> = Vec::new();
    for src in sources.iter().rev() {
        let name = src.file_name().map(PathBuf::from).unwrap_or_default();
        stack.push((src.clone(), name));
    }
    while let Some((path, name)) = stack.pop() {
        if ctx.cancelled() {
            return None;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                ctx.record_skip(&path, format!("cannot read: {e}"));
                continue;
            }
        };
        if meta.is_dir() {
            match fs::read_dir(&path) {
                Ok(rd) => {
                    let mut children: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
                    children.sort();
                    for child in children.into_iter().rev() {
                        stack.push((path.join(&child), name.join(&child)));
                    }
                }
                Err(e) => ctx.record_skip(&path, format!("cannot read folder: {e}")),
            }
        } else if meta.is_file() || meta.file_type().is_symlink() {
            ctx.progress.files_total += 1;
            if meta.is_file() {
                ctx.progress.bytes_total += meta.len();
            }
        } else {
            ctx.record_skip(&path, "skipped: not a regular file, folder or link".into());
            continue;
        }
        items.push(Item { path, name, meta });
        ctx.tick();
    }
    Some(items)
}

/// Reads exactly `remaining` bytes of a file, failing if it ends early
/// and stopping when the job is cancelled.
struct Fixed<'a, R> {
    inner: R,
    remaining: u64,
    cancel: &'a AtomicBool,
}

impl<R: Read> Read for Fixed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(crate::vfs::cancelled_error());
        }
        if self.remaining == 0 {
            return Ok(0);
        }
        let cap = buf
            .len()
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..cap])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the file shrank while it was being archived",
            ));
        }
        self.remaining -= n as u64;
        Ok(n)
    }
}

/// Copies a file into `out`, updating progress.
fn copy_file(ctx: &mut Ctx, item: &Item, out: &mut dyn Write) -> io::Result<Flow> {
    let file = open_no_follow(&item.path)?;
    let mut buf = vec![0u8; 1 << 20];
    let cancel = Arc::clone(ctx.cancel_flag());
    let mut src = Fixed {
        inner: file,
        remaining: item.meta.len(),
        cancel: &cancel,
    };
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) if ctx.cancelled() => return Ok(Flow::Stop),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        out.write_all(&buf[..n])?;
        ctx.progress.bytes_done += n as u64;
        ctx.tick();
    }
    Ok(Flow::Done)
}

fn link_target(path: &Path) -> io::Result<PathBuf> {
    fs::read_link(path)
}

fn zip_name(name: &Path) -> String {
    name.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn zip_time(meta: &Metadata) -> zip::DateTime {
    let secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let (y, m, d) = crate::vfs::civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    u16::try_from(y)
        .ok()
        .and_then(|y| {
            zip::DateTime::from_date_and_time(y, m as u8, d as u8, h as u8, mi as u8, s as u8).ok()
        })
        .unwrap_or_default()
}

#[cfg(unix)]
fn mode_of(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_of(meta: &Metadata) -> u32 {
    if meta.is_dir() { 0o755 } else { 0o644 }
}

fn zip_error(e: zip::result::ZipError) -> io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        other => io::Error::other(other),
    }
}

fn write_zip(ctx: &mut Ctx, file: File, items: &[Item]) -> io::Result<Flow> {
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    for item in items {
        if ctx.cancelled() {
            return Ok(Flow::Stop);
        }
        ctx.progress.current = Some(item.path.clone());
        let name = zip_name(&item.name);
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::DEFLATE)
            .unix_permissions(mode_of(&item.meta))
            .last_modified_time(zip_time(&item.meta));
        if item.meta.is_dir() {
            zip.add_directory(format!("{name}/"), opts)
                .map_err(zip_error)?;
        } else if item.meta.file_type().is_symlink() {
            let target = link_target(&item.path)?;
            zip.add_symlink(name, target.to_string_lossy(), opts)
                .map_err(zip_error)?;
            ctx.progress.files_done += 1;
        } else {
            let opts = opts.large_file(item.meta.len() >= u64::from(u32::MAX));
            zip.start_file(name, opts).map_err(zip_error)?;
            if copy_file(ctx, item, &mut zip)? == Flow::Stop {
                return Ok(Flow::Stop);
            }
            ctx.progress.files_done += 1;
        }
        ctx.tick();
    }
    let mut out = zip
        .finish()
        .map_err(zip_error)?
        .into_inner()
        .map_err(|e| e.into_error())?;
    out.flush()?;
    out.sync_all()?;
    Ok(Flow::Done)
}

fn tar_header(meta: &Metadata) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_metadata_in_mode(meta, tar::HeaderMode::Complete);
    h
}

/// Writes the tar stream; returns the flow and the inner writer.
fn write_tar<W: Write>(ctx: &mut Ctx, out: W, items: &[Item]) -> io::Result<(Flow, W)> {
    let mut builder = tar::Builder::new(out);
    builder.follow_symlinks(false);
    for item in items {
        if ctx.cancelled() {
            return Ok((Flow::Stop, builder.into_inner()?));
        }
        ctx.progress.current = Some(item.path.clone());
        let mut header = tar_header(&item.meta);
        if item.meta.is_dir() {
            header.set_size(0);
            builder.append_data(&mut header, &item.name, io::empty())?;
        } else if item.meta.file_type().is_symlink() {
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder.append_link(&mut header, &item.name, link_target(&item.path)?)?;
            ctx.progress.files_done += 1;
        } else {
            let cancel = Arc::clone(ctx.cancel_flag());
            let reader = Progressed {
                inner: Fixed {
                    inner: open_no_follow(&item.path)?,
                    remaining: item.meta.len(),
                    cancel: &cancel,
                },
                ctx: &mut *ctx,
            };
            match builder.append_data(&mut header, &item.name, reader) {
                Ok(()) => {}
                Err(_) if ctx.cancelled() => return Ok((Flow::Stop, builder.into_inner()?)),
                Err(e) => return Err(e),
            }
            ctx.progress.files_done += 1;
        }
        ctx.tick();
    }
    Ok((Flow::Done, builder.into_inner()?))
}

/// Counts bytes read into the job's progress.
struct Progressed<'a, R> {
    inner: R,
    ctx: &'a mut Ctx,
}

impl<R: Read> Read for Progressed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.ctx.progress.bytes_done += n as u64;
        self.ctx.tick();
        Ok(n)
    }
}

/// Never fails: errors end the input and are kept for later.
struct SafeRead<R> {
    inner: R,
    error: Arc<Mutex<Option<io::Error>>>,
}

impl<R: Read> Read for SafeRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.inner.read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    store(&self.error, e);
                    return Ok(0);
                }
            }
        }
    }
}

/// Never fails: after an error everything is discarded and the error kept.
struct SafeWrite<W> {
    inner: W,
    error: Arc<Mutex<Option<io::Error>>>,
    failed: bool,
}

impl<W: Write> Write for SafeWrite<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.failed
            && let Err(e) = self.inner.write_all(buf)
        {
            self.failed = true;
            store(&self.error, e);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.failed
            && let Err(e) = self.inner.flush()
        {
            self.failed = true;
            store(&self.error, e);
        }
        Ok(())
    }
}

fn store(slot: &Mutex<Option<io::Error>>, e: io::Error) {
    let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(e);
    }
}

/// tar.zst: the tar is written into a pipe that a compressor thread reads
/// (the Zstandard encoder pulls its input).
fn write_tar_zst(ctx: &mut Ctx, file: File, items: &[Item]) -> io::Result<Flow> {
    let (reader, writer) = io::pipe()?;
    let error = Arc::new(Mutex::new(None));
    let thread_error = Arc::clone(&error);
    let compressor = std::thread::Builder::new()
        .name("farm-zstd".into())
        .spawn(move || {
            let source = SafeRead {
                inner: reader,
                error: Arc::clone(&thread_error),
            };
            let mut drain = SafeWrite {
                inner: BufWriter::new(file),
                error: Arc::clone(&thread_error),
                failed: false,
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ruzstd::encoding::compress(
                    source,
                    &mut drain,
                    ruzstd::encoding::CompressionLevel::Fastest,
                );
            }));
            if done.is_err() {
                store(&thread_error, io::Error::other("the compressor failed"));
            }
            let _ = drain.flush();
            if let Ok(file) = drain.inner.into_inner()
                && let Err(e) = file.sync_all()
            {
                store(&thread_error, e);
            }
        })?;
    let result = write_tar(ctx, BufWriter::new(writer), items).and_then(|(flow, mut w)| {
        w.flush()?;
        Ok(flow)
    });
    // The writer is dropped by now, so the compressor sees the end.
    let _ = compressor.join();
    let flow = result?;
    if let Some(e) = error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(e);
    }
    Ok(flow)
}
