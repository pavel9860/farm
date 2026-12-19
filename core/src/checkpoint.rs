//! Checkpoints: a snapshot of a folder kept outside it, so what other
//! programs (a coding agent, a script, a slip of `rm -rf`) changed or
//! deleted can be listed and put back.
//!
//! Small files are copied, larger ones hard-linked: a link keeps the data
//! when the original is deleted or replaced but follows an in-place
//! rewrite, which is why the copy threshold is configurable. Symbolic
//! links are recreated (Unix) and never followed. The snapshot is written
//! to a `.partial` folder and renamed into place when complete.

mod changes;
mod snapshot;

pub use changes::{Change, ChangeKind, changes};
pub use snapshot::create;

use crate::state::{escape_path, unescape_path};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const META: &str = "meta";
const TREE: &str = "tree";
const HEADER: &str = "farm-checkpoint 1";

/// What a checkpoint may take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Files below this many bytes are copied; larger ones are linked.
    pub copy_below: u64,
    /// Names skipped wherever they occur.
    pub ignore: Vec<OsString>,
    /// Most bytes copied because a link was impossible or the file is
    /// small; going over fails the checkpoint.
    pub max_copy_bytes: u64,
    /// Most entries taken.
    pub max_entries: u64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            copy_below: crate::config::DEFAULT_COPY_BELOW,
            ignore: vec!["target".into(), "node_modules".into()],
            max_copy_bytes: 4 << 30,
            max_entries: 1_000_000,
        }
    }
}

/// A stored snapshot of one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    /// Unique name, also the folder it is stored in.
    pub id: String,
    /// The folder that was snapshotted.
    pub root: PathBuf,
    /// When it was taken.
    pub created: SystemTime,
    /// Files and folders in it.
    pub entries: u64,
    /// Bytes copied (the rest is hard-linked).
    pub copied: u64,
    /// Names the snapshot skipped.
    pub ignore: Vec<OsString>,
    /// Where it is stored.
    pub dir: PathBuf,
}

impl Checkpoint {
    /// The snapshot's files, laid out like the original folder.
    pub fn tree(&self) -> PathBuf {
        self.dir.join(TREE)
    }

    /// Whether `rel` (relative to the root) lies inside an ignored name.
    pub fn ignores(&self, rel: &Path) -> bool {
        rel.components()
            .any(|c| self.ignore.iter().any(|n| n.as_os_str() == c.as_os_str()))
    }

    fn meta_text(&self) -> Option<String> {
        let mut out = format!("{HEADER}\n");
        let secs = self.created.duration_since(UNIX_EPOCH).ok()?.as_secs();
        out += &format!("root\t{}\n", escape_path(&self.root)?);
        out += &format!(
            "created\t{secs}\nentries\t{}\ncopied\t{}\n",
            self.entries, self.copied
        );
        for name in &self.ignore {
            out += &format!("ignore\t{}\n", escape_path(Path::new(name))?);
        }
        Some(out)
    }

    fn from_meta(id: &str, dir: &Path, text: &str) -> Option<Checkpoint> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let (mut root, mut created, mut entries, mut copied) = (None, None, 0, 0);
        let mut ignore = Vec::new();
        for line in lines {
            let (key, value) = line.split_once('\t')?;
            match key {
                "root" => root = unescape_path(value),
                "created" => created = Some(UNIX_EPOCH + Duration::from_secs(value.parse().ok()?)),
                "entries" => entries = value.parse().ok()?,
                "copied" => copied = value.parse().ok()?,
                "ignore" => ignore.push(unescape_path(value)?.into_os_string()),
                _ => {}
            }
        }
        Some(Checkpoint {
            id: id.to_owned(),
            root: root?,
            created: created?,
            entries,
            copied,
            ignore,
            dir: dir.to_path_buf(),
        })
    }

    fn write_meta(&self) -> io::Result<()> {
        let text = self
            .meta_text()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path cannot be stored"))?;
        fs::write(self.dir.join(META), text)
    }
}

/// The checkpoints in `store`, newest first. Folders that are not
/// complete checkpoints are ignored.
pub fn list(store: &Path) -> Vec<Checkpoint> {
    let Ok(read) = fs::read_dir(store) else {
        return Vec::new();
    };
    let mut found: Vec<Checkpoint> = read
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_owned();
            if id.ends_with(".partial") {
                return None;
            }
            let dir = e.path();
            let text = fs::read_to_string(dir.join(META)).ok()?;
            Checkpoint::from_meta(&id, &dir, &text)
        })
        .collect();
    found.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
    found
}

/// The checkpoints of `root` in `store`, newest first.
pub fn for_root(store: &Path, root: &Path) -> Vec<Checkpoint> {
    list(store).into_iter().filter(|c| c.root == root).collect()
}

/// The checkpoint to compare `path` with: of all those whose folder holds
/// `path`, the one for the innermost folder, newest first among equals.
pub fn covering(store: &Path, path: &Path) -> Option<Checkpoint> {
    list(store)
        .into_iter()
        .filter(|c| path.starts_with(&c.root))
        .max_by(|a, b| {
            let depth = |c: &Checkpoint| c.root.components().count();
            depth(a)
                .cmp(&depth(b))
                .then_with(|| a.created.cmp(&b.created))
                .then_with(|| a.id.cmp(&b.id))
        })
}

/// Deletes a checkpoint. Its files are unlinked, never followed, so
/// hard-linked originals stay.
pub fn remove(checkpoint: &Checkpoint) -> io::Result<()> {
    fs::remove_dir_all(&checkpoint.dir)
}

/// Removes the oldest checkpoints of `root` beyond `keep`; returns how
/// many went.
pub fn prune(store: &Path, root: &Path, keep: usize) -> usize {
    for_root(store, root)
        .iter()
        .skip(keep)
        .filter(|c| remove(c).is_ok())
        .count()
}
