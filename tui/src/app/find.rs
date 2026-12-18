//! Alt+F7: recursive find on a background thread with streamed results.

use super::dialog::Form;
use super::{App, Screen};
use crate::keys::{alt_char, plain};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::find::{FindOptions, FindSummary, find_in_tree};
use farm_core::glob::Mask;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// Messages from the search thread.
enum FindMsg {
    Match(PathBuf),
    Done(FindSummary),
}

/// State of the find results screen.
pub struct FindScreen {
    root: PathBuf,
    description: String,
    results: Vec<PathBuf>,
    cursor: usize,
    /// First visible result row; maintained by rendering.
    pub scroll: usize,
    summary: Option<FindSummary>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<FindMsg>,
}

impl FindScreen {
    /// Starts searching under `root` on a new thread.
    pub fn start(root: &Path, options: FindOptions, description: String) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let dir = root.to_path_buf();
        thread::Builder::new()
            .name("farm-find".into())
            .spawn(move || {
                let summary = find_in_tree(&dir, &options, &flag, |path| {
                    let _ = tx.send(FindMsg::Match(path));
                });
                let _ = tx.send(FindMsg::Done(summary));
            })?;
        Ok(FindScreen {
            root: root.to_path_buf(),
            description,
            results: Vec::new(),
            cursor: 0,
            scroll: 0,
            summary: None,
            cancel,
            rx,
        })
    }

    /// Takes in whatever the thread has sent. Returns whether anything came.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.rx.try_recv() {
                Ok(FindMsg::Match(path)) => self.results.push(path),
                Ok(FindMsg::Done(summary)) => self.summary = Some(summary),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.summary.is_none() {
                        self.summary = Some(FindSummary {
                            cancelled: true,
                            ..FindSummary::default()
                        });
                    }
                    break;
                }
            }
            changed = true;
        }
        changed
    }

    /// Directory searched.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What is searched for, for the title.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Paths found so far.
    pub fn results(&self) -> &[PathBuf] {
        &self.results
    }

    /// Highlighted result.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Final totals, once the search ended.
    pub fn summary(&self) -> Option<&FindSummary> {
        self.summary.as_ref()
    }

    /// Whether the search is still running.
    pub fn running(&self) -> bool {
        self.summary.is_none()
    }

    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for FindScreen {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl App {
    pub(super) fn start_find(&mut self, form: &Form) {
        let mask_text = form.text(0).trim();
        let mask_text = if mask_text.is_empty() { "*" } else { mask_text };
        let name = match Mask::new(mask_text) {
            Ok(mask) => mask,
            Err(err) => {
                self.error_box("Find", format!("{mask_text}: {err}"));
                return;
            }
        };
        let content = Some(form.text(1).to_owned()).filter(|c| !c.is_empty());
        let mut description = mask_text.to_owned();
        if let Some(text) = &content {
            description.push_str(&format!(" containing \"{text}\""));
        }
        let options = FindOptions {
            name: Some(name),
            content,
            case_sensitive: form.checked(0),
            ..FindOptions::default()
        };
        let root = self.active_panel().cwd().to_path_buf();
        match FindScreen::start(&root, options, description) {
            Ok(screen) => self.screen = Screen::Find(Box::new(screen)),
            Err(err) => self.error_box("Find", err.to_string()),
        }
    }

    pub(super) fn find_key(&mut self, key: KeyEvent) {
        let page = usize::from(self.size.1.saturating_sub(4)).max(1);
        let Screen::Find(f) = &mut self.screen else {
            return;
        };
        let last = f.results.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => {
                f.cancel();
                self.screen = Screen::Panels;
            }
            KeyCode::Up => f.cursor = f.cursor.saturating_sub(1),
            KeyCode::Down => f.cursor = (f.cursor + 1).min(last),
            KeyCode::PageUp => f.cursor = f.cursor.saturating_sub(page),
            KeyCode::PageDown => f.cursor = (f.cursor + page).min(last),
            KeyCode::Home => f.cursor = 0,
            KeyCode::End => f.cursor = last,
            KeyCode::Enter => {
                let Some(path) = f.results.get(f.cursor).cloned() else {
                    return;
                };
                f.cancel();
                self.screen = Screen::Panels;
                self.jump_to(&path);
            }
            KeyCode::Char('p' | 'P') if plain(&key) || alt_char(&key, 'p') => {
                f.cancel();
                let title = format!("Find: {}", f.description);
                let paths = std::mem::take(&mut f.results);
                self.screen = Screen::Panels;
                if paths.is_empty() {
                    self.info("Nothing found to show in the panel");
                } else {
                    self.panels[self.active].panelize(title, paths);
                }
            }
            _ => {}
        }
    }

    /// Points the active panel at `path`: its directory, cursor on it.
    pub(super) fn jump_to(&mut self, path: &Path) {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let a = self.active;
        let stay = self.panels[a].cwd() == dir && !self.panels[a].is_temporary();
        if !stay && !self.change_dir(a, dir) {
            return;
        }
        if !self.panels[a].select_name(name) {
            self.refresh_panel(a);
            self.panels[a].select_name(name);
        }
    }
}
