//! Alt+F10: the directory tree shown in place of the active panel.
//! Directory reads run on worker threads; the tree updates as they
//! arrive.

use super::App;
use crate::keys::{ctrl_char, is_printable};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::tree::{DirLister, DirTree, FsLister, TreeChild};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

type Listing = (PathBuf, io::Result<Vec<TreeChild>>);

/// State of the tree view.
pub struct TreeScreen {
    panel: usize,
    tree: DirTree,
    search: Option<String>,
    tx: Sender<Listing>,
    rx: Receiver<Listing>,
    /// First visible row; maintained by rendering.
    pub scroll: usize,
}

impl TreeScreen {
    /// The panel the tree stands in for.
    pub fn panel(&self) -> usize {
        self.panel
    }

    /// The tree model.
    pub fn tree(&self) -> &DirTree {
        &self.tree
    }

    /// The type-to-search text, while searching.
    pub fn search(&self) -> Option<&str> {
        self.search.as_deref()
    }

    /// Lists `dirs` in order on a worker thread. The thread stops early
    /// once the tree view is gone.
    fn load(&self, dirs: Vec<PathBuf>) {
        let tx = self.tx.clone();
        let _ = thread::Builder::new()
            .name("farm-tree".into())
            .spawn(move || {
                for dir in dirs {
                    let listing = FsLister.list(&dir);
                    if tx.send((dir, listing)).is_err() {
                        break;
                    }
                }
            });
    }

    /// Applies finished directory reads. Returns whether any arrived.
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((dir, listing)) = self.rx.try_recv() {
            self.tree.apply(&dir, listing);
            changed = true;
        }
        changed
    }
}

impl App {
    /// Opens the tree in place of the active panel, expanded along its
    /// directory.
    pub(super) fn open_tree(&mut self) {
        let a = self.active;
        let panel = &self.panels[a];
        let (tree, chain) = DirTree::open(panel.host_dir(), panel.show_hidden());
        let (tx, rx) = mpsc::channel();
        let screen = TreeScreen {
            panel: a,
            tree,
            search: None,
            tx,
            rx,
            scroll: 0,
        };
        screen.load(chain);
        self.quick_search = None;
        self.nav.tree = Some(screen);
    }

    /// Closes the tree; the panel changes to the selected directory.
    fn close_tree(&mut self) {
        let Some(screen) = self.nav.tree.take() else {
            return;
        };
        let i = screen.panel;
        let Some(dir) = screen.tree.selected_path().map(Path::to_path_buf) else {
            return;
        };
        if dir != self.panels[i].cwd() || self.panels[i].is_temporary() {
            self.change_dir(i, &dir);
        }
    }

    pub(super) fn tree_key(&mut self, key: KeyEvent) {
        let page = self
            .list_rect(self.active)
            .map_or(1, |r| usize::from(r.height).max(1));
        let Some(screen) = self.nav.tree.as_mut() else {
            return;
        };
        let mods = key.modifiers;
        let none = mods.is_empty();
        let tree = &mut screen.tree;
        if screen.search.is_some() {
            match key.code {
                KeyCode::Esc => {
                    screen.search = None;
                    return;
                }
                KeyCode::Backspace => {
                    if let Some(text) = screen.search.as_mut() {
                        text.pop();
                    }
                    return;
                }
                KeyCode::Char(c) if is_printable(&key) => {
                    let mut candidate = screen.search.clone().unwrap_or_default();
                    candidate.push(c);
                    if tree.search(&candidate, false) {
                        screen.search = Some(candidate);
                    }
                    return;
                }
                _ if ctrl_char(&key, 'j')
                    || (key.code == KeyCode::Enter && mods == KeyModifiers::CONTROL) =>
                {
                    let text = screen.search.clone().unwrap_or_default();
                    tree.search(&text, true);
                    return;
                }
                _ => screen.search = None,
            }
        }
        match key.code {
            KeyCode::Up if none => tree.move_cursor(-1),
            KeyCode::Down if none => tree.move_cursor(1),
            KeyCode::PageUp if none => tree.move_cursor(-(page as isize)),
            KeyCode::PageDown if none => tree.move_cursor(page as isize),
            KeyCode::Home if none => tree.set_cursor(0),
            KeyCode::End if none => tree.set_cursor(usize::MAX),
            KeyCode::Left if none => tree.collapse_or_parent(),
            KeyCode::Right if none => {
                if let Some(dir) = tree.expand_or_enter() {
                    screen.load(vec![dir]);
                }
            }
            KeyCode::Enter if none => self.close_tree(),
            KeyCode::Esc => self.close_tree(),
            KeyCode::F(10) if mods == KeyModifiers::ALT => self.close_tree(),
            _ if ctrl_char(&key, 'h') => {
                let i = screen.panel;
                let show = !self.panels[i].show_hidden();
                self.panels[i].set_show_hidden(show);
                if let Some(screen) = self.nav.tree.as_mut() {
                    screen.tree.set_show_hidden(show);
                }
            }
            KeyCode::Char(c) if is_printable(&key) => {
                let text = c.to_string();
                if tree.search(&text, false) {
                    screen.search = Some(text);
                }
            }
            _ => {}
        }
    }
}
