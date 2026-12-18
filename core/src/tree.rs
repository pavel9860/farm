//! Directory tree model for the tree panel (Alt+F10).
//!
//! The tree is loaded lazily: a node's subdirectories are read only when
//! it is expanded, never by a scan of the disk. The model itself does no
//! I/O. Operations that need a directory read return the directory's
//! path; the caller lists it with a [`DirLister`] (normally on a worker
//! thread) and hands the result back to [`DirTree::apply`]. A tree opened
//! on a directory starts expanded along the path to it.
//!
//! Symlinks to directories are shown, but a node whose canonical path is
//! the canonical path of one of its ancestors is a cycle and is never
//! expanded.

use crate::entry::is_hidden;
use crate::sort::natural_cmp;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A subdirectory reported by a [`DirLister`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeChild {
    /// File name.
    pub name: OsString,
    /// Hidden (dot-prefixed on Unix, hidden attribute on Windows).
    pub hidden: bool,
    /// The entry is a symlink (to a directory).
    pub symlink: bool,
    /// Canonical path of a symlink's target; `None` for plain
    /// directories, whose canonical path follows from their parent's.
    pub canonical: Option<PathBuf>,
}

/// Lists the subdirectories of a directory.
pub trait DirLister: Send + Sync {
    /// Subdirectories of `dir` (including symlinks that resolve to
    /// directories), in any order.
    fn list(&self, dir: &Path) -> io::Result<Vec<TreeChild>>;
}

/// The real filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct FsLister;

impl DirLister for FsLister {
    fn list(&self, dir: &Path) -> io::Result<Vec<TreeChild>> {
        let mut out = Vec::new();
        for dirent in fs::read_dir(dir)?.flatten() {
            let Ok(file_type) = dirent.file_type() else {
                continue;
            };
            let path = dirent.path();
            let (symlink, canonical) = if file_type.is_dir() {
                (false, None)
            } else if file_type.is_symlink() && path.is_dir() {
                (true, crate::platform::canonicalize(&path).ok())
            } else {
                continue;
            };
            let name = dirent.file_name();
            let meta = fs::symlink_metadata(&path).ok();
            out.push(TreeChild {
                hidden: is_hidden(&name, meta.as_ref()),
                name,
                symlink,
                canonical,
            });
        }
        Ok(out)
    }
}

/// Load state of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadState {
    /// Children never requested.
    Unloaded,
    /// A read is outstanding.
    Loading,
    /// Children known.
    Loaded,
    /// The read failed with this message.
    Failed(String),
}

#[derive(Debug, Clone)]
struct Node {
    name: String,
    path: PathBuf,
    depth: usize,
    parent: Option<usize>,
    children: Vec<usize>,
    state: LoadState,
    expanded: bool,
    hidden: bool,
    symlink: bool,
    canonical: Option<PathBuf>,
    cycle: bool,
}

/// One visible row of the tree, for rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow<'a> {
    /// Display name (the root shows its full path).
    pub name: &'a str,
    /// The directory.
    pub path: &'a Path,
    /// Nesting level, 0 for the root.
    pub depth: usize,
    /// Children are shown.
    pub expanded: bool,
    /// Load state.
    pub state: &'a LoadState,
    /// Children are loaded and there are none (visible or not).
    pub empty: bool,
    /// The directory is a symlink.
    pub symlink: bool,
    /// The directory leads back to one of its ancestors.
    pub cycle: bool,
}

/// The tree.
#[derive(Debug, Clone)]
pub struct DirTree {
    nodes: Vec<Node>,
    by_path: HashMap<PathBuf, usize>,
    visible: Vec<usize>,
    cursor: usize,
    show_hidden: bool,
    expand_on_load: HashSet<PathBuf>,
    reveal: Option<PathBuf>,
    /// The directory the tree was opened on; it and its ancestors are
    /// shown even when hidden.
    opened: PathBuf,
}

impl DirTree {
    /// A tree rooted at the filesystem root of `dir` (absolute,
    /// normalized), set to expand along the path down to `dir` itself and
    /// to put the cursor on it. Returns the tree and the directories to
    /// list, root first; apply them in that order.
    pub fn open(dir: &Path, show_hidden: bool) -> (DirTree, Vec<PathBuf>) {
        let chain: Vec<PathBuf> = dir
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(Path::to_path_buf)
            .collect();
        let root = chain.first().cloned().unwrap_or_else(|| dir.to_path_buf());
        let node = Node {
            name: root.display().to_string(),
            path: root.clone(),
            depth: 0,
            parent: None,
            children: Vec::new(),
            state: LoadState::Loading,
            expanded: false,
            hidden: false,
            symlink: false,
            canonical: Some(root.clone()),
            cycle: false,
        };
        let mut tree = DirTree {
            nodes: vec![node],
            by_path: HashMap::from([(root, 0)]),
            visible: vec![0],
            cursor: 0,
            show_hidden,
            expand_on_load: chain.iter().cloned().collect(),
            reveal: Some(dir.to_path_buf()),
            opened: dir.to_path_buf(),
        };
        tree.rebuild();
        (tree, chain)
    }

    /// Takes in the result of listing `dir`. Results for directories the
    /// tree doesn't contain are ignored.
    pub fn apply(&mut self, dir: &Path, result: io::Result<Vec<TreeChild>>) {
        let Some(&id) = self.by_path.get(dir) else {
            return;
        };
        let expand = self.expand_on_load.remove(dir);
        match result {
            Ok(children) => {
                let mut keyed: Vec<(String, TreeChild)> = children
                    .into_iter()
                    .map(|c| (c.name.to_string_lossy().to_lowercase(), c))
                    .collect();
                keyed.sort_by(|a, b| natural_cmp(&a.0, &b.0).then_with(|| a.1.name.cmp(&b.1.name)));
                let ids = keyed
                    .into_iter()
                    .map(|(_, child)| self.add_child(id, child))
                    .collect();
                let node = &mut self.nodes[id];
                node.children = ids;
                node.state = LoadState::Loaded;
                node.expanded |= expand;
            }
            Err(err) => self.nodes[id].state = LoadState::Failed(err.to_string()),
        }
        let selected = self.selected_id();
        self.rebuild();
        self.restore(selected);
        self.try_reveal();
    }

    fn add_child(&mut self, parent: usize, child: TreeChild) -> usize {
        let p = &self.nodes[parent];
        let path = p.path.join(&child.name);
        if let Some(&existing) = self.by_path.get(&path) {
            return existing;
        }
        let canonical = match child.canonical {
            Some(c) => Some(c),
            None if child.symlink => None,
            None => p.canonical.as_ref().map(|c| c.join(&child.name)),
        };
        let cycle = canonical.as_ref().is_some_and(|c| {
            self.ancestor_ids(parent)
                .any(|a| self.nodes[a].canonical.as_ref() == Some(c))
        });
        let node = Node {
            name: child.name.to_string_lossy().into_owned(),
            depth: p.depth + 1,
            parent: Some(parent),
            children: Vec::new(),
            state: LoadState::Unloaded,
            expanded: false,
            hidden: child.hidden,
            symlink: child.symlink,
            canonical,
            cycle,
            path: path.clone(),
        };
        self.nodes.push(node);
        let id = self.nodes.len() - 1;
        self.by_path.insert(path, id);
        id
    }

    /// `id` and its ancestors, nearest first.
    fn ancestor_ids(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(id), |&i| self.nodes[i].parent)
    }

    fn try_reveal(&mut self) {
        let Some(target) = self.reveal.clone() else {
            return;
        };
        if let Some(&id) = self.by_path.get(&target) {
            self.reveal = None;
            self.restore(Some(id));
        }
    }

    fn restore(&mut self, id: Option<usize>) {
        if let Some(pos) = id.and_then(|id| self.visible.iter().position(|&v| v == id)) {
            self.cursor = pos;
        }
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
    }

    fn rebuild(&mut self) {
        let mut visible = Vec::with_capacity(self.visible.len());
        let mut stack = vec![0];
        while let Some(id) = stack.pop() {
            visible.push(id);
            let node = &self.nodes[id];
            if node.expanded {
                stack.extend(node.children.iter().rev().filter(|&&c| self.shown(c)));
            }
        }
        self.visible = visible;
    }

    /// Whether node `id` passes the hidden filter.
    fn shown(&self, id: usize) -> bool {
        let node = &self.nodes[id];
        self.show_hidden || !node.hidden || self.opened.starts_with(&node.path)
    }

    fn selected_id(&self) -> Option<usize> {
        self.visible.get(self.cursor).copied()
    }

    /// Visible rows, top to bottom.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = TreeRow<'_>> {
        self.visible.iter().map(move |&id| {
            let n = &self.nodes[id];
            TreeRow {
                name: &n.name,
                path: &n.path,
                depth: n.depth,
                expanded: n.expanded,
                state: &n.state,
                empty: n.state == LoadState::Loaded && n.children.is_empty(),
                symlink: n.symlink,
                cycle: n.cycle,
            }
        })
    }

    /// Number of visible rows.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// Always false: the root row is always shown.
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// Cursor position among the visible rows.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The directory under the cursor.
    pub fn selected_path(&self) -> Option<&Path> {
        self.selected_id().map(|id| self.nodes[id].path.as_path())
    }

    /// Whether a directory read is still outstanding for the path the
    /// tree was opened on.
    pub fn revealing(&self) -> bool {
        self.reveal.is_some()
    }

    /// Moves the cursor by `delta` rows, clamped.
    pub fn move_cursor(&mut self, delta: isize) {
        self.cursor = self
            .cursor
            .saturating_add_signed(delta)
            .min(self.visible.len().saturating_sub(1));
        self.reveal = None;
    }

    /// Puts the cursor on row `index`, clamped.
    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = index.min(self.visible.len().saturating_sub(1));
        self.reveal = None;
    }

    /// Expands the cursor node. Returns the directory to list when its
    /// children are not loaded yet; cycles and failed reads don't expand.
    pub fn expand(&mut self) -> Option<PathBuf> {
        let id = self.selected_id()?;
        let node = &mut self.nodes[id];
        if node.cycle {
            return None;
        }
        match node.state {
            LoadState::Loaded => {
                node.expanded = true;
                self.rebuild();
                None
            }
            LoadState::Unloaded => {
                node.state = LoadState::Loading;
                self.expand_on_load.insert(node.path.clone());
                Some(node.path.clone())
            }
            LoadState::Loading | LoadState::Failed(_) => None,
        }
    }

    /// Right arrow: expands a collapsed node, or moves to the first
    /// visible child of an expanded one. Returns a directory to list.
    pub fn expand_or_enter(&mut self) -> Option<PathBuf> {
        let id = self.selected_id()?;
        if self.nodes[id].expanded {
            if self
                .visible
                .get(self.cursor + 1)
                .is_some_and(|&c| self.nodes[c].parent == Some(id))
            {
                self.move_cursor(1);
            }
            return None;
        }
        self.expand()
    }

    /// Left arrow: collapses an expanded node, or moves to the parent of a
    /// collapsed one.
    pub fn collapse_or_parent(&mut self) {
        let Some(id) = self.selected_id() else {
            return;
        };
        self.reveal = None;
        if self.nodes[id].expanded {
            self.nodes[id].expanded = false;
            self.rebuild();
            self.restore(Some(id));
        } else if let Some(parent) = self.nodes[id].parent {
            self.restore(Some(parent));
        }
    }

    /// Shows or hides hidden directories, keeping the cursor on the same
    /// node when it stays visible (on its nearest visible ancestor
    /// otherwise).
    pub fn set_show_hidden(&mut self, show: bool) {
        let selected = self.selected_id();
        self.show_hidden = show;
        self.rebuild();
        let target =
            selected.and_then(|id| self.ancestor_ids(id).find(|a| self.visible.contains(a)));
        self.restore(target);
    }

    /// Moves the cursor to the next loaded node whose name starts with
    /// `prefix` (ignoring case), in tree order from the cursor (or after
    /// it when `from_next`), wrapping around. Collapsed ancestors of the
    /// match are expanded; hidden nodes are skipped unless shown. Returns
    /// whether a node matched.
    pub fn search(&mut self, prefix: &str, from_next: bool) -> bool {
        let needle = prefix.to_lowercase();
        let order = self.tree_order();
        let Some(here) = self
            .selected_id()
            .and_then(|id| order.iter().position(|&o| o == id))
        else {
            return false;
        };
        let start = here + usize::from(from_next);
        let found = (0..order.len())
            .map(|step| order[(start + step) % order.len()])
            .find(|&id| self.nodes[id].name.to_lowercase().starts_with(&needle));
        let Some(id) = found else {
            return false;
        };
        let ancestors: Vec<usize> = self.ancestor_ids(id).skip(1).collect();
        for a in ancestors {
            self.nodes[a].expanded = true;
        }
        self.rebuild();
        self.restore(Some(id));
        self.reveal = None;
        true
    }

    /// All loaded nodes that pass the hidden filter, with their
    /// ancestors, in depth-first order.
    fn tree_order(&self) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![0];
        while let Some(id) = stack.pop() {
            order.push(id);
            stack.extend(
                self.nodes[id]
                    .children
                    .iter()
                    .rev()
                    .filter(|&&c| self.shown(c)),
            );
        }
        order
    }
}
