//! External-change detection -- REV-002.
//!
//! [`DirWatcher`] gets push notifications (inotify, FSEvents,
//! ReadDirectoryChangesW, kqueue) for the few directories the panels show,
//! falling back to periodic polling where the native API is unavailable, and
//! reports which of those directories changed so the panel can re-read it.

use notify::event::ModifyKind;
use notify::{
    Event, EventKind, EventKindMask, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher,
    WatcherKind,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Scan interval of the polling backend.
pub const POLL_INTERVAL: Duration = Duration::from_millis(1500);

/// Which notification mechanism watches a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchBackend {
    /// The platform's push API (notify's recommended watcher).
    Native,
    /// Periodic rescans every [`POLL_INTERVAL`].
    Poll,
}

/// State shared with the notify callback threads.
#[derive(Debug, Default)]
struct Shared {
    /// Path spellings an event may use (as given, absolute, canonical) ->
    /// the watched directories (as given to `set_dirs`) reachable under
    /// that spelling. Several directories share a spelling when one is a
    /// symbolic link to another, e.g. both panels on `/x` and `/link-to-x`.
    keys: HashMap<PathBuf, HashSet<PathBuf>>,
    /// Watched directories with events since the last drain.
    dirty: HashSet<PathBuf>,
    /// Watched directories that were themselves removed or renamed: their
    /// native watch is gone and is re-armed by the next `set_dirs`.
    stale: HashSet<PathBuf>,
}

impl Shared {
    fn record(&mut self, event: notify::Result<Event>) {
        let (kind, paths, rescan) = match event {
            Ok(ev) => {
                let rescan = ev.need_rescan();
                (Some(ev.kind), ev.paths, rescan)
            }
            Err(err) => (None, err.paths, false),
        };
        if kind.is_some_and(|k| k.is_access()) {
            return;
        }
        if rescan || paths.is_empty() {
            let all: Vec<PathBuf> = self.keys.values().flatten().cloned().collect();
            self.dirty.extend(all);
            return;
        }
        let gone = matches!(
            kind,
            None | Some(EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)))
        );
        for path in &paths {
            // The directory itself: its own listing may be gone.
            let own = self.dirs_at(path);
            if gone {
                self.stale.extend(own.iter().cloned());
            }
            self.dirty.extend(own);
            // An entry of a watched directory (including a watched subdirectory).
            if let Some(parent) = path.parent() {
                let dirs = self.dirs_at(parent);
                self.dirty.extend(dirs);
            }
        }
    }

    /// The watched directories reachable at `path`, under whatever spelling
    /// the backend used: as reported, and with links resolved, so a link and
    /// its target are both found from either name.
    fn dirs_at(&self, path: &Path) -> HashSet<PathBuf> {
        let mut found: HashSet<PathBuf> = self.keys.get(path).cloned().unwrap_or_default();
        if let Ok(real) = std::fs::canonicalize(path)
            && let Some(dirs) = self.keys.get(&real)
        {
            found.extend(dirs.iter().cloned());
        }
        found
    }

    fn forget(&mut self, dir: &Path) {
        self.keys.retain(|_, dirs| {
            dirs.remove(dir);
            !dirs.is_empty()
        });
        self.dirty.remove(dir);
        self.stale.remove(dir);
    }
}

/// Spellings under which events for `dir` may be reported.
fn path_keys(dir: &Path) -> Vec<PathBuf> {
    let mut keys = vec![dir.to_path_buf()];
    keys.extend(std::path::absolute(dir).ok());
    keys.extend(std::fs::canonicalize(dir).ok());
    keys
}

/// Non-recursive watcher for the handful of directories the panels show.
///
/// Events are folded into a per-directory "changed" flag inside the callback,
/// so memory stays proportional to the number of watched directories no
/// matter how many events arrive between drains.
pub struct DirWatcher {
    native: Option<RecommendedWatcher>,
    poll: Option<PollWatcher>,
    primary: WatchBackend,
    watched: HashMap<PathBuf, WatchBackend>,
    /// Parent folders watched only to see their child being renamed or
    /// deleted (Windows reports a folder's own removal only to its parent).
    parents: HashMap<PathBuf, usize>,
    shared: Arc<Mutex<Shared>>,
    last_reported: HashMap<PathBuf, Instant>,
    poll_interval: Duration,
    held: HashSet<PathBuf>,
}

impl Default for DirWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl DirWatcher {
    /// Creates a watcher on the native backend, or the polling one if the
    /// native backend cannot be created. Never fails.
    pub fn new() -> Self {
        Self::with_backend(WatchBackend::Native)
    }

    /// Creates a watcher preferring `backend`. `Native` still falls back to
    /// polling when the platform API is unavailable; if even the polling
    /// thread cannot start, directories are simply never reported.
    pub fn with_backend(backend: WatchBackend) -> Self {
        Self::with_backend_and_interval(backend, POLL_INTERVAL)
    }

    /// [`with_backend`](Self::with_backend) with the polling backend
    /// scanning every `interval` instead of [`POLL_INTERVAL`].
    pub fn with_backend_and_interval(backend: WatchBackend, interval: Duration) -> Self {
        let mut w = Self {
            native: None,
            poll: None,
            primary: WatchBackend::Poll,
            watched: HashMap::new(),
            parents: HashMap::new(),
            shared: Arc::new(Mutex::new(Shared::default())),
            poll_interval: interval,
            last_reported: HashMap::new(),
            held: HashSet::new(),
        };
        if backend == WatchBackend::Native && RecommendedWatcher::kind() != WatcherKind::PollWatcher
        {
            let config = notify::Config::default().with_event_kinds(EventKindMask::CORE);
            w.native = RecommendedWatcher::new(w.handler(), config).ok();
            if w.native.is_some() {
                w.primary = WatchBackend::Native;
            }
        }
        if w.native.is_none() {
            w.ensure_poll();
        }
        w
    }

    fn handler(&self) -> impl Fn(notify::Result<Event>) + Send + 'static {
        let shared = Arc::clone(&self.shared);
        move |event| lock(&shared).record(event)
    }

    fn ensure_poll(&mut self) -> Option<&mut PollWatcher> {
        if self.poll.is_none() {
            let config = notify::Config::default()
                .with_poll_interval(self.poll_interval)
                .with_event_kinds(EventKindMask::CORE);
            self.poll = PollWatcher::new(self.handler(), config).ok();
        }
        self.poll.as_mut()
    }

    /// The backend new directories are watched with.
    pub fn backend(&self) -> WatchBackend {
        self.primary
    }

    /// The backend watching `dir`, or `None` if it is not being watched
    /// (never requested, or both backends failed to watch it).
    pub fn backend_for(&self, dir: &Path) -> Option<WatchBackend> {
        self.watched.get(dir).copied()
    }

    /// Makes `dirs` the watched set: unwatches directories no longer listed,
    /// watches new ones, and re-arms directories that were deleted or renamed
    /// since (call it again after such a change is reported). A directory the
    /// native backend refuses is polled instead; one neither backend can
    /// watch (e.g. it does not exist) is retried by the next call.
    pub fn set_dirs(&mut self, dirs: &[PathBuf]) {
        let stale: Vec<PathBuf> = lock(&self.shared).stale.drain().collect();
        for dir in stale {
            if self.watched.contains_key(&dir) {
                self.unwatch(&dir);
            }
        }
        let wanted: HashSet<&PathBuf> = dirs.iter().collect();
        let removed: Vec<PathBuf> = self
            .watched
            .keys()
            .filter(|d| !wanted.contains(d))
            .cloned()
            .collect();
        for dir in removed {
            self.unwatch(&dir);
            self.last_reported.remove(&dir);
            self.held.remove(&dir);
        }
        for dir in dirs {
            if !self.watched.contains_key(dir) {
                self.watch(dir);
            }
        }
    }

    fn watch(&mut self, dir: &Path) {
        {
            let mut shared = lock(&self.shared);
            for key in path_keys(dir) {
                shared
                    .keys
                    .entry(key)
                    .or_default()
                    .insert(dir.to_path_buf());
            }
        }
        let native_ok = self
            .native
            .as_mut()
            .is_some_and(|w| w.watch(dir, RecursiveMode::NonRecursive).is_ok());
        let backend = if native_ok {
            Some(WatchBackend::Native)
        } else {
            self.ensure_poll()
                .and_then(|w| w.watch(dir, RecursiveMode::NonRecursive).ok())
                .map(|()| WatchBackend::Poll)
        };
        match backend {
            Some(b) => {
                self.watched.insert(dir.to_path_buf(), b);
                if cfg!(windows) && b == WatchBackend::Native {
                    self.watch_parent(dir);
                }
            }
            None => lock(&self.shared).forget(dir),
        }
    }

    fn watch_parent(&mut self, dir: &Path) {
        let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        let count = self.parents.entry(parent.to_path_buf()).or_insert(0);
        *count += 1;
        if *count == 1
            && !self.watched.contains_key(parent)
            && let Some(w) = self.native.as_mut()
        {
            let _ = w.watch(parent, RecursiveMode::NonRecursive);
        }
    }

    fn unwatch_parent(&mut self, dir: &Path) {
        let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        let Some(count) = self.parents.get_mut(parent) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.parents.remove(parent);
            if !self.watched.contains_key(parent)
                && let Some(w) = self.native.as_mut()
            {
                let _ = w.unwatch(parent);
            }
        }
    }

    fn unwatch(&mut self, dir: &Path) {
        // Backends watch the resolved directory, so unwatching one spelling
        // of a linked folder would also drop the watch the other still uses.
        let removed = self.watched.remove(dir);
        let resolved = std::fs::canonicalize(dir).ok();
        let shared_with_other = resolved.as_ref().is_some_and(|r| {
            self.watched.iter().any(|(d, b)| {
                Some(b) == removed.as_ref() && std::fs::canonicalize(d).ok().as_ref() == Some(r)
            })
        });
        if shared_with_other {
            lock(&self.shared).forget(dir);
            return;
        }
        // Errors mean the watch is already gone (e.g. the directory was deleted).
        match removed {
            Some(WatchBackend::Native) => {
                if let Some(w) = self.native.as_mut() {
                    let _ = w.unwatch(dir);
                }
                if cfg!(windows) {
                    self.unwatch_parent(dir);
                }
            }
            Some(WatchBackend::Poll) => {
                if let Some(w) = self.poll.as_mut() {
                    let _ = w.unwatch(dir);
                }
            }
            None => {}
        }
        lock(&self.shared).forget(dir);
    }

    /// Watched directories with any create/modify/remove/rename event (for
    /// an entry or for the directory itself) since the last drain, sorted
    /// and deduplicated. Never blocks on the file system.
    pub fn drain(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = lock(&self.shared).dirty.drain().collect();
        dirs.sort();
        dirs
    }

    /// Like [`drain`](Self::drain), but a directory reported less than
    /// `min_interval` before `now` is held back and returned by a later call
    /// once the interval has passed, so bursts cause at most one refresh per
    /// interval and the last change is never lost.
    pub fn drain_debounced(&mut self, now: Instant, min_interval: Duration) -> Vec<PathBuf> {
        self.held.extend(self.drain());
        let last = &mut self.last_reported;
        let mut out = Vec::new();
        self.held.retain(|dir| {
            let due = last
                .get(dir)
                .is_none_or(|&t| now.saturating_duration_since(t) >= min_interval);
            if due {
                last.insert(dir.clone(), now);
                out.push(dir.clone());
            }
            !due
        });
        out.sort();
        out
    }

    /// Earliest instant at which a directory held back by
    /// [`drain_debounced`](Self::drain_debounced) becomes due, if any.
    pub fn next_due(&self, min_interval: Duration) -> Option<Instant> {
        self.held
            .iter()
            .filter_map(|d| self.last_reported.get(d))
            .map(|&t| t + min_interval)
            .min()
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::CreateKind;

    fn register(shared: &mut Shared, dir: &Path) {
        for key in path_keys(dir) {
            shared
                .keys
                .entry(key)
                .or_default()
                .insert(dir.to_path_buf());
        }
    }

    fn created(path: PathBuf) -> notify::Result<Event> {
        Ok(Event::new(EventKind::Create(CreateKind::File)).add_path(path))
    }

    /// Native backends differ in which spelling of a linked directory they
    /// put in events (FSEvents resolves links, inotify keeps the watched
    /// name). Whatever they report, every watched spelling must be marked.
    #[cfg(unix)]
    #[test]
    fn an_event_in_any_spelling_marks_every_spelling() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        let link = tmp.path().join("link");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let canonical = std::fs::canonicalize(&real).unwrap();
        for reported in [real.clone(), link.clone(), canonical] {
            let mut shared = Shared::default();
            register(&mut shared, &real);
            register(&mut shared, &link);
            shared.record(created(reported.join("new.txt")));
            let dirty: HashSet<_> = shared.dirty.iter().cloned().collect();
            assert_eq!(
                dirty,
                HashSet::from([real.clone(), link.clone()]),
                "event under {reported:?}"
            );
        }
    }

    #[test]
    fn unrelated_directories_stay_clean_and_removal_marks_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let mut shared = Shared::default();
        register(&mut shared, &a);
        register(&mut shared, &b);
        shared.record(created(a.join("x")));
        assert_eq!(shared.dirty, HashSet::from([a.clone()]));
        shared.record(Ok(Event::new(EventKind::Remove(
            notify::event::RemoveKind::Folder,
        ))
        .add_path(b.clone())));
        assert!(shared.stale.contains(&b) && !shared.stale.contains(&a));
    }

    #[test]
    fn access_events_and_rescans() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        std::fs::create_dir(&a).unwrap();
        let mut shared = Shared::default();
        register(&mut shared, &a);
        shared.record(Ok(Event::new(EventKind::Access(
            notify::event::AccessKind::Read,
        ))
        .add_path(a.join("f"))));
        assert!(shared.dirty.is_empty(), "reads are not changes");
        shared.record(Ok(Event::new(EventKind::Other)
            .add_path(a.clone())
            .set_flag(notify::event::Flag::Rescan)));
        assert!(shared.dirty.contains(&a), "rescan marks everything");
    }
}
