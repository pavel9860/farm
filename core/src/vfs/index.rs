//! The in-memory tree of an archive's entries, built once per archive
//! from its untrusted entry names.
//!
//! Names are normalized by [`VPath::from_entry_name`]; refused names are
//! left out and recorded in [`Index::hidden`] with the reason. Each path
//! appears once: the first entry with a name wins, later entries with the
//! same name are hidden, and so are entries below a file or symbolic
//! link (a link is never treated as a folder). Folders that only appear
//! as parents of other entries are synthesized.

use super::path::VPath;
use super::{VfsEntry, VfsKind};
use std::collections::HashMap;
use std::io;
use std::time::SystemTime;

/// Where a backend finds an entry's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DataRef {
    /// No data: folders and links.
    None,
    /// The entry's position in the archive's own directory (zip).
    Index(usize),
    /// Offset of the data in the (decompressed) tar stream, and whether the
    /// entry is sparse.
    Offset { offset: u64, sparse: bool },
    /// The entry's name as the external tool knows it.
    Name(String),
    /// The whole decompressed stream (a single compressed file).
    Whole,
}

/// One entry as read from an archive, before normalization.
#[derive(Debug, Clone)]
pub(crate) struct RawEntry {
    pub name: String,
    pub kind: VfsKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: Option<u32>,
    pub encrypted: bool,
    pub data: DataRef,
}

impl RawEntry {
    pub fn new(name: impl Into<String>, kind: VfsKind, size: u64, data: DataRef) -> RawEntry {
        RawEntry {
            name: name.into(),
            kind,
            size,
            modified: None,
            mode: None,
            encrypted: false,
            data,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Node {
    pub path: VPath,
    pub entry: VfsEntry,
    pub data: DataRef,
    children: Vec<usize>,
    /// Came from an entry rather than being synthesized as a parent.
    explicit: bool,
}

/// Builds an [`Index`].
pub(crate) struct IndexBuilder {
    nodes: Vec<Node>,
    by_path: HashMap<VPath, usize>,
    hidden: Vec<(String, String)>,
    max_entries: usize,
}

/// The finished tree.
#[derive(Debug)]
pub(crate) struct Index {
    nodes: Vec<Node>,
    by_path: HashMap<VPath, usize>,
    hidden: Vec<(String, String)>,
}

fn dir_entry(name: &str) -> VfsEntry {
    VfsEntry {
        name: name.to_owned(),
        kind: VfsKind::Dir,
        size: 0,
        modified: None,
        mode: None,
        encrypted: false,
        link_to_dir: false,
    }
}

fn too_many(max: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the archive has more than {max} entries"),
    )
}

impl IndexBuilder {
    pub fn new(max_entries: usize) -> IndexBuilder {
        let root = Node {
            path: VPath::root(),
            entry: dir_entry(""),
            data: DataRef::None,
            children: Vec::new(),
            explicit: true,
        };
        let mut by_path = HashMap::new();
        by_path.insert(VPath::root(), 0);
        IndexBuilder {
            nodes: vec![root],
            by_path,
            hidden: Vec::new(),
            max_entries,
        }
    }

    fn hide(&mut self, raw: &str, why: impl Into<String>) {
        if self.hidden.len() < 1000 {
            self.hidden.push((raw.to_owned(), why.into()));
        }
    }

    /// Adds one entry; fails only when the archive has too many entries.
    pub fn add(&mut self, raw: RawEntry) -> io::Result<()> {
        let path = match VPath::from_entry_name(&raw.name) {
            Ok(p) => p,
            Err(super::path::NameError::Empty) if raw.kind == VfsKind::Dir => return Ok(()),
            Err(err) => {
                self.hide(&raw.name, err.to_string());
                return Ok(());
            }
        };
        let Some(parent) = self.ensure_parents(&path, &raw.name)? else {
            return Ok(());
        };
        let name = path.file_name().unwrap_or_default().to_owned();
        if let Some(&at) = self.by_path.get(&path) {
            let existing = &mut self.nodes[at];
            match (&existing.entry.kind, &raw.kind) {
                (VfsKind::Dir, VfsKind::Dir) if !existing.explicit => {
                    existing.explicit = true;
                    existing.entry.modified = raw.modified;
                    existing.entry.mode = raw.mode;
                }
                (VfsKind::Dir, VfsKind::Dir) => {}
                (VfsKind::Dir, _) => self.hide(&raw.name, "a folder has the same name"),
                _ => self.hide(&raw.name, "duplicate name"),
            }
            return Ok(());
        }
        if self.nodes.len() >= self.max_entries {
            return Err(too_many(self.max_entries));
        }
        let size = if raw.kind == VfsKind::File {
            raw.size
        } else {
            0
        };
        let at = self.nodes.len();
        self.nodes.push(Node {
            path: path.clone(),
            entry: VfsEntry {
                name,
                kind: raw.kind,
                size,
                modified: raw.modified,
                mode: raw.mode,
                encrypted: raw.encrypted,
                link_to_dir: false,
            },
            data: raw.data,
            children: Vec::new(),
            explicit: true,
        });
        self.nodes[parent].children.push(at);
        self.by_path.insert(path, at);
        Ok(())
    }

    /// Creates the missing parent folders of `path`; returns the parent's
    /// node, or `None` (entry hidden) when a parent is not a folder.
    fn ensure_parents(&mut self, path: &VPath, raw: &str) -> io::Result<Option<usize>> {
        let mut at = 0;
        let mut current = VPath::root();
        let comps: Vec<&str> = path.components().collect();
        for comp in &comps[..comps.len().saturating_sub(1)] {
            let Some(next) = current.join(comp) else {
                self.hide(raw, "invalid name");
                return Ok(None);
            };
            current = next;
            match self.by_path.get(&current) {
                Some(&n) if self.nodes[n].entry.kind == VfsKind::Dir => at = n,
                Some(_) => {
                    self.hide(raw, "a parent is not a folder");
                    return Ok(None);
                }
                None => {
                    if self.nodes.len() >= self.max_entries {
                        return Err(too_many(self.max_entries));
                    }
                    let n = self.nodes.len();
                    self.nodes.push(Node {
                        path: current.clone(),
                        entry: dir_entry(comp),
                        data: DataRef::None,
                        children: Vec::new(),
                        explicit: false,
                    });
                    self.nodes[at].children.push(n);
                    self.by_path.insert(current.clone(), n);
                    at = n;
                }
            }
        }
        Ok(Some(at))
    }

    pub fn finish(self) -> Index {
        Index {
            nodes: self.nodes,
            by_path: self.by_path,
            hidden: self.hidden,
        }
    }
}

pub(crate) fn not_found(path: &VPath) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{path}: no such entry in the archive"),
    )
}

impl Index {
    pub fn node(&self, path: &VPath) -> io::Result<&Node> {
        self.by_path
            .get(path)
            .map(|&i| &self.nodes[i])
            .ok_or_else(|| not_found(path))
    }

    pub fn stat(&self, path: &VPath) -> io::Result<VfsEntry> {
        self.node(path).map(|n| n.entry.clone())
    }

    pub fn read_dir(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        let node = self.node(path)?;
        if node.entry.kind != VfsKind::Dir {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{path} is not a folder"),
            ));
        }
        Ok(node
            .children
            .iter()
            .map(|&c| self.nodes[c].entry.clone())
            .collect())
    }

    /// `path` and everything below it, parents before children.
    pub fn walk(&self, path: &VPath) -> io::Result<Vec<(VPath, VfsEntry)>> {
        let start = *self.by_path.get(path).ok_or_else(|| not_found(path))?;
        let mut out = Vec::new();
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            out.push((node.path.clone(), node.entry.clone()));
            stack.extend(node.children.iter().rev());
        }
        Ok(out)
    }

    /// Entries left out, with the reason.
    pub fn hidden(&self) -> &[(String, String)] {
        &self.hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> RawEntry {
        RawEntry::new(name, VfsKind::File, 1, DataRef::Whole)
    }

    fn names(index: &Index, dir: &str) -> Vec<String> {
        index
            .read_dir(&VPath::parse(dir).unwrap())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect()
    }

    #[test]
    fn hides_unsafe_and_duplicate_names() {
        let mut b = IndexBuilder::new(100);
        for name in ["a/x", "../evil", "/abs", "a/x", "a/x/y", "ok"] {
            b.add(file(name)).unwrap();
        }
        let link = RawEntry::new(
            "l",
            VfsKind::Symlink {
                target: "/etc".into(),
            },
            0,
            DataRef::None,
        );
        b.add(link).unwrap();
        b.add(file("l/passwd")).unwrap();
        let index = b.finish();
        assert_eq!(names(&index, ""), ["a", "ok", "l"]);
        assert_eq!(names(&index, "a"), ["x"]);
        assert_eq!(index.hidden().len(), 5);
    }

    #[test]
    fn caps_the_number_of_entries() {
        let mut b = IndexBuilder::new(3);
        b.add(file("a")).unwrap();
        b.add(file("b")).unwrap();
        assert!(b.add(file("c")).is_err());
    }
}
