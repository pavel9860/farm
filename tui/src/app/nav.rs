//! Navigation state that outlives a single directory listing: folder
//! history, frecency, bookmarks, their persistence in the data
//! directory, the optional zoxide import, and the overlays and tree view
//! that use them.

use super::App;
use super::bookmark_menu::BookmarkMenu;
use super::drive_menu::DriveMenu;
use super::jump::JumpBox;
use super::tree::TreeScreen;
use crossterm::event::KeyEvent;
use farm_core::bookmarks::{self, Bookmarks};
use farm_core::dir_history::{self, DirHistory};
use farm_core::fileops::free_numbered_path;
use farm_core::frecency::{self, Frecency};
use farm_core::state::{self, StateWriter};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Minimum time between two saves of the state files.
const SAVE_INTERVAL: Duration = Duration::from_secs(1);

/// How long `zoxide query` may run.
const ZOXIDE_TIMEOUT: Duration = Duration::from_secs(2);

/// Directories and their zoxide scores.
type ZoxideScores = Vec<(PathBuf, f64)>;

/// A box drawn over the panels that takes the keys while open.
pub enum Overlay {
    /// Ctrl+B: folder bookmarks.
    Bookmarks(BookmarkMenu),
    /// Ctrl+G: frecency jump.
    Jump(JumpBox),
    /// Alt+F1 / Alt+F2: drives and mount points.
    Drives(DriveMenu),
}

/// Which state files have unsaved changes.
#[derive(Debug, Default, Clone, Copy)]
struct Dirty {
    bookmarks: bool,
    frecency: bool,
    history: bool,
}

/// Where state is saved, and the thread that saves it.
struct Store {
    dir: PathBuf,
    writer: StateWriter,
}

/// History, frecency, bookmarks and the views over them.
pub(super) struct NavState {
    pub(super) bookmarks: Bookmarks,
    pub(super) frecency: Frecency,
    pub(super) history: DirHistory,
    pub(super) overlay: Option<Overlay>,
    pub(super) tree: Option<TreeScreen>,
    /// Directories and scores imported from zoxide.
    pub(super) zoxide: ZoxideScores,
    zoxide_rx: Option<Receiver<io::Result<ZoxideScores>>>,
    store: Option<Store>,
    dirty: Dirty,
    last_save: Option<Instant>,
}

impl NavState {
    pub(super) fn new() -> NavState {
        NavState {
            bookmarks: Bookmarks::new(),
            frecency: Frecency::new(),
            history: DirHistory::new(dir_history::DEFAULT_CAPACITY),
            overlay: None,
            tree: None,
            zoxide: Vec::new(),
            zoxide_rx: None,
            store: None,
            dirty: Dirty::default(),
            last_save: None,
        }
    }

    /// Writes every changed state file.
    fn save(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        let dirty = std::mem::take(&mut self.dirty);
        let file = |name: &str| store.dir.join(name);
        if dirty.bookmarks {
            let text = self.bookmarks.to_toml();
            store
                .writer
                .save(file(bookmarks::FILE_NAME), text.into_bytes());
        }
        if dirty.frecency {
            let text = self.frecency.to_text();
            store
                .writer
                .save(file(frecency::FILE_NAME), text.into_bytes());
        }
        if dirty.history {
            let text = self.history.to_text();
            store
                .writer
                .save(file(dir_history::FILE_NAME), text.into_bytes());
        }
    }
}

impl Drop for NavState {
    fn drop(&mut self) {
        self.save();
    }
}

/// Seconds since the Unix epoch, the clock of the frecency database.
pub(super) fn epoch_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Reads state file `name` from `dir`. A file that can't be read or
/// parsed is renamed to `<name>.corrupt` so the next save doesn't destroy
/// it; a file with invalid entries, which the next save would drop, is
/// copied there first. An earlier backup is never replaced: the new one
/// gets a numbered name. The warning says where the file was kept.
fn load<T>(
    dir: &Path,
    name: &str,
    parse: impl FnOnce(&str) -> Result<(T, usize), String>,
    warnings: &mut Vec<String>,
) -> Option<T> {
    let path = dir.join(name);
    let text = match state::read_text(&path) {
        Ok(None) => return None,
        Ok(Some(text)) => Ok(text),
        Err(err) => Err(err.to_string()),
    };
    let parsed = text.as_deref().map_err(Clone::clone).and_then(parse);
    match parsed {
        Ok((value, 0)) => Some(value),
        Ok((value, skipped)) => {
            let kept = match text.as_deref().map(|t| keep_copy(dir, name, t)) {
                Ok(Ok(backup)) => format!("; the file was kept as {}", display_name(&backup)),
                _ => String::new(),
            };
            warnings.push(format!("{name}: {skipped} invalid entries ignored{kept}"));
            Some(value)
        }
        Err(err) => {
            let kept = match set_aside(dir, name) {
                Ok(backup) => format!("; kept as {}", display_name(&backup)),
                Err(_) => String::new(),
            };
            warnings.push(format!(
                "{name} is unreadable and was ignored ({err}){kept}"
            ));
            None
        }
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A path for a backup of state file `name` that nothing occupies:
/// `<name>.corrupt`, else a numbered variant of it.
fn free_backup(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let first = dir.join(format!("{name}.corrupt"));
    match std::fs::symlink_metadata(&first) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(first),
        Err(e) => Err(e),
        Ok(_) => free_numbered_path(dir, std::ffi::OsStr::new(&format!("{name}.corrupt"))),
    }
}

/// Moves state file `name` to a free backup name.
fn set_aside(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let backup = free_backup(dir, name)?;
    std::fs::rename(dir.join(name), &backup)?;
    Ok(backup)
}

/// Writes `text` (the content of state file `name`) to a free backup
/// name, never replacing anything.
fn keep_copy(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    let backup = free_backup(dir, name)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    Ok(backup)
}

impl App {
    /// Loads bookmarks, frecency and folder history from `dir` and saves
    /// them there from now on (in the background, atomically). Files
    /// that are missing start empty; unreadable ones are set aside with a
    /// warning in the status line.
    pub fn with_data_dir(mut self, dir: PathBuf) -> App {
        let mut warnings = Vec::new();
        let nav = &mut self.nav;
        if let Some(b) = load(
            &dir,
            bookmarks::FILE_NAME,
            Bookmarks::from_toml,
            &mut warnings,
        ) {
            nav.bookmarks = b;
        }
        let parse_frecency = |t: &str| Ok(Frecency::from_text(t));
        if let Some(f) = load(&dir, frecency::FILE_NAME, parse_frecency, &mut warnings) {
            nav.frecency = f;
        }
        let parse_history = |t: &str| Ok(DirHistory::from_text(t, dir_history::DEFAULT_CAPACITY));
        if let Some(mut h) = load(&dir, dir_history::FILE_NAME, parse_history, &mut warnings) {
            for d in nav.history.dirs() {
                h.push(d);
            }
            nav.history = h;
        }
        match StateWriter::new() {
            Ok(writer) => nav.store = Some(Store { dir, writer }),
            Err(err) => warnings.push(format!("State will not be saved: {err}")),
        }
        for panel in 0..2 {
            let cwd = self.panels[panel].cwd().to_path_buf();
            self.nav.frecency.visit(&cwd, epoch_now());
        }
        self.nav.dirty.frecency = true;
        if !warnings.is_empty() {
            self.error(warnings.join("; "));
        }
        self
    }

    /// Starts importing zoxide's directories in the background; they are
    /// merged into the jump candidates once `zoxide` answers. Failures
    /// (no zoxide installed, timeout) are silently ignored.
    pub fn enable_zoxide(&mut self) {
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("farm-zoxide-query".into())
            .spawn(move || {
                let _ = tx.send(farm_core::zoxide::query_scores(ZOXIDE_TIMEOUT));
            });
        if spawned.is_ok() {
            self.nav.zoxide_rx = Some(rx);
        }
    }

    /// The bookmark list.
    pub fn bookmarks(&self) -> &Bookmarks {
        &self.nav.bookmarks
    }

    /// The frecency database.
    pub fn frecency(&self) -> &Frecency {
        &self.nav.frecency
    }

    /// The open overlay (bookmarks menu, jump box or drive menu), if any.
    pub fn overlay(&self) -> Option<&Overlay> {
        self.nav.overlay.as_ref()
    }

    /// The open overlay with the bookmarks it may list, for rendering
    /// (which keeps the overlay's scroll position).
    pub fn overlay_with_bookmarks(&mut self) -> Option<(&mut Overlay, &Bookmarks)> {
        let nav = &mut self.nav;
        nav.overlay.as_mut().map(|o| (o, &nav.bookmarks))
    }

    /// The tree view, when open.
    pub fn tree_view(&self) -> Option<&TreeScreen> {
        self.nav.tree.as_ref()
    }

    /// Mutable tree view, for rendering's scroll bookkeeping.
    pub fn tree_view_mut(&mut self) -> Option<&mut TreeScreen> {
        self.nav.tree.as_mut()
    }

    /// Records that panel `i` now shows its directory: folder history and
    /// frecency.
    pub(super) fn record_visit(&mut self, i: usize) {
        if self.panels[i].is_temporary() || self.panels[i].is_archive() {
            return;
        }
        if self.panels[i].is_remote() {
            self.nav.history.push(&self.visit_path(i));
            self.nav.dirty.history = true;
            return;
        }
        let cwd = self.panels[i].cwd().to_path_buf();
        self.nav.history.push(&cwd);
        self.nav.frecency.visit(&cwd, epoch_now());
        self.nav.dirty.history = true;
        self.nav.dirty.frecency = true;
    }

    /// Marks the bookmarks as changed.
    pub(super) fn bookmarks_changed(&mut self) {
        self.nav.dirty.bookmarks = true;
    }

    /// Forgets a directory the jump list or history pointed to that no
    /// longer exists.
    pub(super) fn forget_dir(&mut self, dir: &Path) {
        self.nav.frecency.remove(dir);
        self.nav.history.remove(dir);
        self.nav.dirty.frecency = true;
        self.nav.dirty.history = true;
    }

    /// Changes the active panel to `dir`, recording the visit. A missing
    /// directory is reported in the status line (and forgotten when
    /// `forget` is set); other failures open an error box.
    pub(super) fn go_to_dir(&mut self, dir: &Path, what: &str, forget: bool) -> bool {
        let a = self.active;
        if let Some(changed) = self.sftp_change_dir(a, dir) {
            return changed;
        }
        match self.panels[a].change_dir(dir) {
            Ok(()) => {
                self.after_dir_change(a);
                true
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let mut text = format!("{what}: {} no longer exists", dir.display());
                if forget {
                    self.forget_dir(dir);
                    text.push_str("; removed from the jump list");
                }
                self.error(text);
                false
            }
            Err(err) => {
                self.error_box("Change directory", format!("{}: {err}", dir.display()));
                false
            }
        }
    }

    /// Background work of the navigation views and periodic saving.
    pub(super) fn nav_tick(&mut self, now: Instant) {
        if let Some(rx) = &self.nav.zoxide_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.nav.zoxide = result.unwrap_or_default();
                    self.nav.zoxide_rx = None;
                    self.refresh_jump_results();
                }
                Err(TryRecvError::Disconnected) => self.nav.zoxide_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(tree) = self.nav.tree.as_mut() {
            self.dirty |= tree.poll();
        }
        match self.nav.overlay.as_mut() {
            Some(Overlay::Bookmarks(menu)) => self.dirty |= menu.poll(),
            Some(Overlay::Drives(menu)) => self.dirty |= menu.poll(),
            _ => {}
        }
        let d = self.nav.dirty;
        let due = self
            .nav
            .last_save
            .is_none_or(|t| now.saturating_duration_since(t) >= SAVE_INTERVAL);
        if (d.bookmarks || d.frecency || d.history) && due {
            self.nav.save();
            self.nav.last_save = Some(now);
        }
        let errors = self
            .nav
            .store
            .as_ref()
            .map(|s| s.writer.take_errors())
            .unwrap_or_default();
        if let Some(last) = errors.into_iter().last() {
            self.error(last);
        }
    }

    /// Pastes into the jump box query or a bookmark label being edited.
    /// Returns whether the tree view or an overlay is open (and so took
    /// the paste, even if it has no input for it).
    pub(super) fn nav_paste(&mut self, text: &str) -> bool {
        let text = super::dialog::single_line(text);
        match self.nav.overlay.as_mut() {
            Some(Overlay::Jump(jump)) => {
                jump.paste(&text);
                self.refresh_jump_results();
                true
            }
            Some(Overlay::Bookmarks(menu)) => {
                menu.paste(&text);
                true
            }
            Some(Overlay::Drives(_)) => true,
            None => self.nav.tree.is_some(),
        }
    }

    /// Routes a key to the tree view or the open overlay. Returns whether
    /// one of them took it.
    pub(super) fn nav_key(&mut self, key: KeyEvent) -> bool {
        if self.nav.tree.is_some() {
            self.tree_key(key);
            return true;
        }
        match self.nav.overlay {
            Some(Overlay::Bookmarks(_)) => self.bookmark_menu_key(key),
            Some(Overlay::Jump(_)) => self.jump_key(key),
            Some(Overlay::Drives(_)) => self.drive_menu_key(key),
            None => return false,
        }
        true
    }
}
