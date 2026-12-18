//! Ctrl+B: the folder bookmarks menu, and Ctrl+Shift+digit to set a
//! bookmark's digit.

use super::App;
use super::dialog::edit_line;
use super::nav::Overlay;
use crate::keys::plain;
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::command_line::CommandLine;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

/// State of the bookmarks menu. The items themselves are the app's
/// [`Bookmarks`](farm_core::bookmarks::Bookmarks).
pub struct BookmarkMenu {
    cursor: usize,
    /// First visible row; maintained by rendering.
    pub scroll: usize,
    edit: Option<CommandLine>,
    missing: HashSet<PathBuf>,
    rx: Option<Receiver<HashSet<PathBuf>>>,
}

impl BookmarkMenu {
    /// A menu over `paths`, checking in the background which of them no
    /// longer exist.
    fn open(paths: Vec<PathBuf>) -> BookmarkMenu {
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("farm-bookmark-check".into())
            .spawn(move || {
                let missing = paths
                    .into_iter()
                    .filter(|p| !p.is_dir() && !super::sftp::is_remote_entry(p))
                    .collect();
                let _ = tx.send(missing);
            });
        BookmarkMenu {
            cursor: 0,
            scroll: 0,
            edit: None,
            missing: HashSet::new(),
            rx: spawned.ok().map(|_| rx),
        }
    }

    /// Highlighted bookmark.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The label being edited (F4), if any.
    pub fn editing(&self) -> Option<&CommandLine> {
        self.edit.as_ref()
    }

    /// Whether `path` was found missing when the menu opened.
    pub fn is_missing(&self, path: &Path) -> bool {
        self.missing.contains(path)
    }

    /// Inserts pasted text into the label being edited, if any.
    pub(super) fn paste(&mut self, text: &str) {
        if let Some(line) = self.edit.as_mut() {
            line.insert_str(text);
        }
    }

    /// Takes in the result of the existence check. Returns whether it came.
    pub(super) fn poll(&mut self) -> bool {
        match self.rx.as_ref().map(Receiver::try_recv) {
            Some(Ok(missing)) => {
                self.missing = missing;
                self.rx = None;
                true
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.rx = None;
                false
            }
            _ => false,
        }
    }
}

impl App {
    /// Opens the bookmarks menu, cursor on the active directory's
    /// bookmark if there is one.
    pub(super) fn open_bookmark_menu(&mut self) {
        let paths = self
            .nav
            .bookmarks
            .items()
            .iter()
            .map(|b| b.path.clone())
            .collect();
        let mut menu = BookmarkMenu::open(paths);
        menu.cursor = self
            .nav
            .bookmarks
            .position(&self.visit_path(self.active))
            .unwrap_or(0);
        self.nav.overlay = Some(Overlay::Bookmarks(menu));
    }

    /// Ctrl+Shift+digit: gives digit `key` to the active directory.
    pub(super) fn set_bookmark_key(&mut self, key: u8) {
        let cwd = self.visit_path(self.active);
        if self.nav.bookmarks.set_key(key, cwd.clone()).is_some() {
            self.bookmarks_changed();
            self.info(format!("Bookmark {key}: {}", cwd.display()));
        }
    }

    pub(super) fn bookmark_menu_key(&mut self, key: KeyEvent) {
        let count = self.nav.bookmarks.items().len();
        let here = self.visit_path(self.active);
        let Some(Overlay::Bookmarks(menu)) = self.nav.overlay.as_mut() else {
            return;
        };
        if let Some(line) = menu.edit.as_mut() {
            match key.code {
                KeyCode::Esc => menu.edit = None,
                KeyCode::Enter => {
                    let label = line.text().to_owned();
                    let at = menu.cursor;
                    menu.edit = None;
                    self.nav.bookmarks.set_label(at, &label);
                    self.bookmarks_changed();
                }
                _ => {
                    edit_line(line, key);
                }
            }
            return;
        }
        let last = count.saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => self.nav.overlay = None,
            KeyCode::Up => menu.cursor = menu.cursor.saturating_sub(1),
            KeyCode::Down => menu.cursor = (menu.cursor + 1).min(last),
            KeyCode::Home | KeyCode::PageUp => menu.cursor = 0,
            KeyCode::End | KeyCode::PageDown => menu.cursor = last,
            KeyCode::Enter => {
                let at = menu.cursor;
                self.go_bookmark(at);
            }
            KeyCode::Insert => {
                let cwd = here;
                menu.missing.remove(&cwd);
                menu.cursor = self.nav.bookmarks.add(cwd);
                self.bookmarks_changed();
            }
            KeyCode::Delete if count > 0 => {
                self.nav.bookmarks.remove(menu.cursor);
                menu.cursor = menu.cursor.min(count.saturating_sub(2));
                self.bookmarks_changed();
            }
            KeyCode::F(4) if count > 0 => {
                let mut line = CommandLine::new();
                if let Some(b) = self.nav.bookmarks.items().get(menu.cursor) {
                    line.set_text(&b.label);
                }
                menu.edit = Some(line);
            }
            KeyCode::Char(c) if plain(&key) => {
                let index = c
                    .to_digit(10)
                    .and_then(|d| u8::try_from(d).ok())
                    .and_then(|d| {
                        self.nav
                            .bookmarks
                            .items()
                            .iter()
                            .position(|b| b.key == Some(d))
                    });
                if let Some(index) = index {
                    self.go_bookmark(index);
                }
            }
            _ => {}
        }
    }

    /// Closes the menu and changes the active panel to bookmark `index`.
    fn go_bookmark(&mut self, index: usize) {
        let Some(b) = self.nav.bookmarks.items().get(index) else {
            return;
        };
        let path = b.path.clone();
        let what = match b.key {
            Some(k) => format!("Bookmark {k}"),
            None => "Bookmark".to_owned(),
        };
        self.nav.overlay = None;
        self.go_to_dir(&path, &what, false);
    }
}
