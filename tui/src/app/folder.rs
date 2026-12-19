//! Folder reads: background panel refresh and the non-blocking folder change.

use super::{App, NAV_WAIT, PendingNav, Screen, tools};
use farm_core::entry::{self, PanelEntry};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

impl App {
    /// Re-reads a plain local panel on a worker thread so a slow disk or a
    /// huge folder never stalls the UI; other panels refresh in place.
    pub(super) fn refresh_panel_in_background(&mut self, i: usize) {
        if !self.panels[i].is_plain_local() {
            return self.refresh_panel(i);
        }
        let dir = self.panels[i].cwd().to_path_buf();
        let read = dir.clone();
        match tools::task::Task::spawn("read-dir", move |_, _| entry::read_directory(&read)) {
            Ok(task) => self.reads[i] = Some((dir, task)),
            Err(_) => self.refresh_panel(i),
        }
    }

    pub(super) fn poll_reads(&mut self) {
        for i in 0..2 {
            let Some((dir, task)) = self.reads[i].take() else {
                continue;
            };
            match task.poll() {
                tools::task::Polled::Running(_) => self.reads[i] = Some((dir, task)),
                tools::task::Polled::Done(Ok(raw)) => {
                    if self.panels[i].apply_read(&dir, raw).is_some() {
                        self.git.refresh(i);
                        self.dirty = true;
                    }
                }
                _ => self.refresh_panel(i),
            }
        }
    }

    pub(super) fn refresh_panel(&mut self, i: usize) {
        self.dirty = true;
        if self.sftp_refresh(i) {
            return;
        }
        self.git.refresh(i);
        match self.panels[i].refresh() {
            Ok(report) => {
                if let Some(dir) = report.relocated {
                    self.info(format!("Directory was removed; now in {}", dir.display()));
                }
            }
            Err(err) => {
                let cwd = self.panels[i].cwd().display().to_string();
                self.error(format!("Cannot read {cwd}: {err}"));
            }
        }
    }

    /// Changes panel `i` to `target`, reporting failure in a message box.
    /// A plain local folder is read on a worker: a fast read finishes
    /// here, a slow one leaves the old listing up (Esc cancels) and the
    /// change lands from a later tick. Returns false only on failure.
    pub(super) fn change_dir(&mut self, i: usize, target: &Path) -> bool {
        if let Some(changed) = self.sftp_change_dir(i, target) {
            return changed;
        }
        if let Some(dest) = self.panels[i].plan_local_change(target) {
            return self.start_nav(i, dest);
        }
        match self.panels[i].change_dir(target) {
            Ok(()) => {
                self.after_dir_change(i);
                true
            }
            Err(err) => {
                self.error_box("Change directory", format!("{}: {err}", target.display()));
                false
            }
        }
    }

    /// Whether a folder read or a quick-view count is still running.
    pub fn reading(&self) -> bool {
        self.reads.iter().any(Option::is_some)
            || self.navs.iter().any(Option::is_some)
            || self.editing.is_some()
            || matches!(&self.screen, Screen::Editor(e) if e.reload.is_some())
            || self.quick_view.as_ref().is_some_and(|q| q.is_busy())
    }

    /// Test hook: folder reads wait while `hold` is set.
    #[doc(hidden)]
    pub fn hold_folder_reads(&mut self, hold: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.nav_hold = Some(hold);
    }

    pub(super) fn start_nav(&mut self, i: usize, dest: PathBuf) -> bool {
        let read = dest.clone();
        let hold = self.nav_hold.clone();
        let task = match tools::task::Task::spawn("nav", move |_, _| {
            while hold
                .as_ref()
                .is_some_and(|h| h.load(std::sync::atomic::Ordering::Acquire))
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            entry::read_directory(&read)
        }) {
            Ok(task) => task,
            Err(err) => {
                self.error_box("Change directory", err.to_string());
                return false;
            }
        };
        let deadline = Instant::now() + NAV_WAIT;
        loop {
            match task.poll() {
                tools::task::Polled::Running(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                tools::task::Polled::Running(_) => {
                    self.info(format!("Reading {} … (Esc cancels)", dest.display()));
                    self.navs[i] = Some(PendingNav {
                        dest,
                        task,
                        select: None,
                    });
                    return true;
                }
                tools::task::Polled::Done(result) => return self.finish_nav(i, dest, result),
                tools::task::Polled::Lost => {
                    self.error_box("Change directory", "the folder reader stopped".into());
                    return false;
                }
            }
        }
    }

    pub(super) fn finish_nav(
        &mut self,
        i: usize,
        dest: PathBuf,
        result: io::Result<Vec<PanelEntry>>,
    ) -> bool {
        match result {
            Ok(raw) => {
                if !self.panels[i].commit_local_change(dest, raw) {
                    return false;
                }
                self.after_dir_change(i);
                self.dirty = true;
                true
            }
            Err(err) => {
                self.error_box("Change directory", format!("{}: {err}", dest.display()));
                false
            }
        }
    }

    pub(super) fn poll_navs(&mut self) {
        for i in 0..2 {
            let Some(nav) = self.navs[i].take() else {
                continue;
            };
            match nav.task.poll() {
                tools::task::Polled::Running(_) => self.navs[i] = Some(nav),
                tools::task::Polled::Done(result) => {
                    self.message = None;
                    if self.finish_nav(i, nav.dest, result)
                        && let Some(name) = nav.select
                    {
                        self.panels[i].select_name(&name);
                    }
                }
                tools::task::Polled::Lost => self.message = None,
            }
        }
    }

    /// Drops a folder change still reading; whether there was one.
    pub(super) fn cancel_nav(&mut self) -> bool {
        let a = self.active;
        if self.navs[a].take().is_none() {
            return false;
        }
        self.info("Cancelled");
        true
    }
}
