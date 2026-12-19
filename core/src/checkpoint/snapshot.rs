//! Taking a checkpoint.

use super::{Checkpoint, Options, TREE};
use crate::state::escape_path;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn fail(kind: io::ErrorKind, text: impl Into<String>) -> io::Error {
    io::Error::new(kind, text.into())
}

struct Walk<'a> {
    opts: &'a Options,
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(u64),
    entries: u64,
    copied: u64,
}

impl Walk<'_> {
    fn tick(&mut self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(fail(io::ErrorKind::Interrupted, "checkpoint cancelled"));
        }
        self.entries += 1;
        if self.entries > self.opts.max_entries {
            return Err(fail(
                io::ErrorKind::InvalidInput,
                format!(
                    "more than {} entries; checkpoint a smaller folder",
                    self.opts.max_entries
                ),
            ));
        }
        if self.entries.is_multiple_of(256) {
            (self.progress)(self.entries);
        }
        Ok(())
    }

    fn dir(&mut self, src: &Path, dst: &Path) -> io::Result<()> {
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let name = entry.file_name();
            if self.opts.ignore.contains(&name) {
                continue;
            }
            self.tick()?;
            let (from, to) = (entry.path(), dst.join(&name));
            let meta = fs::symlink_metadata(&from)?;
            let kind = meta.file_type();
            if kind.is_dir() {
                fs::create_dir(&to)?;
                self.dir(&from, &to)?;
            } else if kind.is_file() {
                self.file(&from, &to, &meta)?;
            } else if kind.is_symlink() {
                link(&from, &to)?;
            }
        }
        Ok(())
    }

    fn file(&mut self, from: &Path, to: &Path, meta: &fs::Metadata) -> io::Result<()> {
        if meta.len() >= self.opts.copy_below && fs::hard_link(from, to).is_ok() {
            return Ok(());
        }
        self.copied = self.copied.saturating_add(meta.len());
        if self.copied > self.opts.max_copy_bytes {
            return Err(fail(
                io::ErrorKind::StorageFull,
                "too much to copy: put [safety] checkpoint_dir on the same disk as the folder, \
                 so large files can be linked",
            ));
        }
        fs::copy(from, to)?;
        if let Ok(modified) = meta.modified() {
            File::options()
                .write(true)
                .open(to)?
                .set_modified(modified)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> io::Result<()> {
    Ok(())
}

fn slug(root: &Path) -> String {
    let name = root
        .file_name()
        .map_or_else(|| "root".to_owned(), |n| n.to_string_lossy().into_owned());
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if clean.is_empty() {
        "root".into()
    } else {
        clean
    }
}

/// Snapshots `root` into a new checkpoint inside `store`, calling
/// `progress` with the number of entries taken so far. Fails with
/// [`io::ErrorKind::Interrupted`] once `cancel` is set, leaving nothing
/// behind. `store` must not lie inside `root` (or the reverse).
pub fn create(
    root: &Path,
    store: &Path,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<Checkpoint> {
    let root = root.canonicalize()?;
    fs::create_dir_all(store)?;
    let store_real = store.canonicalize()?;
    if store_real.starts_with(&root) || root.starts_with(&store_real) {
        return Err(fail(
            io::ErrorKind::InvalidInput,
            "the checkpoint folder and the folder to snapshot must be separate: \
             set [safety] checkpoint_dir",
        ));
    }
    if escape_path(&root).is_none() {
        return Err(fail(
            io::ErrorKind::InvalidInput,
            "this path cannot be stored",
        ));
    }
    let created = SystemTime::now();
    let secs = created
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut id = format!("{secs:011}-{}", slug(&root));
    let mut n = 1;
    while store_real.join(&id).exists() || store_real.join(format!("{id}.partial")).exists() {
        n += 1;
        id = format!("{secs:011}-{}-{n}", slug(&root));
    }
    let partial: PathBuf = store_real.join(format!("{id}.partial"));
    let result = (|| {
        fs::create_dir(&partial)?;
        fs::create_dir(partial.join(TREE))?;
        let mut walk = Walk {
            opts,
            cancel,
            progress,
            entries: 0,
            copied: 0,
        };
        walk.dir(&root, &partial.join(TREE))?;
        let checkpoint = Checkpoint {
            id: id.clone(),
            root: root.clone(),
            created,
            entries: walk.entries,
            copied: walk.copied,
            ignore: opts.ignore.to_vec(),
            dir: partial.clone(),
        };
        checkpoint.write_meta()?;
        let final_dir = store_real.join(&id);
        fs::rename(&partial, &final_dir)?;
        Ok(Checkpoint {
            dir: final_dir,
            ..checkpoint
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    result
}
