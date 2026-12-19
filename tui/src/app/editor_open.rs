//! Opening and re-encoding files in the editor on a worker thread, so a
//! huge file never stalls the UI.

use super::editor::EditorScreen;
use super::tools::task::{Polled, Task};
use super::{App, NAV_WAIT, Screen};
use farm_core::textedit::{Encoding, TextBuffer};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// A file being read for the editor.
pub(super) struct PendingEdit {
    path: PathBuf,
    task: Task<(), io::Result<TextBuffer>>,
}

/// A re-read in the next encoding that fits, running on a worker.
pub(super) struct Reload {
    task: Task<(), Option<TextBuffer>>,
}

impl App {
    /// Opens `path` in the built-in editor. Files that are not UTF-8 or
    /// look binary open as Latin-1, byte for byte. A fast read opens at
    /// once; a slow one keeps the panels up until it lands (Esc cancels).
    pub(super) fn open_editor(&mut self, path: &Path) {
        let read = path.to_path_buf();
        let task = match Task::once("edit-open", move || TextBuffer::open(&read)) {
            Ok(task) => task,
            Err(err) => return self.error_box("Edit", err.to_string()),
        };
        let deadline = Instant::now() + NAV_WAIT;
        loop {
            match task.poll() {
                Polled::Running(_) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                Polled::Running(_) => {
                    self.info(format!("Reading {} … (Esc cancels)", path.display()));
                    self.editing = Some(PendingEdit {
                        path: path.to_path_buf(),
                        task,
                    });
                    return;
                }
                Polled::Done(result) => return self.finish_open_editor(path, result),
                Polled::Lost => return self.error_box("Edit", "the file reader stopped".into()),
            }
        }
    }

    fn finish_open_editor(&mut self, path: &Path, result: io::Result<TextBuffer>) {
        match result {
            Ok(buf) => {
                let mut screen = EditorScreen::new(buf, path.to_path_buf());
                if self.settings.config.viewer.syntax {
                    screen.highlighter = screen.make_highlighter();
                }
                if screen.buf.encoding() == Encoding::Latin1 {
                    screen.notice =
                        Some("Not UTF-8: opened as Latin-1 (F8 picks another encoding)".into());
                }
                self.screen = Screen::Editor(Box::new(screen));
                self.dirty = true;
            }
            Err(err) => self.error_box(
                "Edit",
                format!("{}: {err} (Shift+F4 uses $EDITOR)", path.display()),
            ),
        }
    }

    /// Takes a finished editor read or re-encoding.
    pub(super) fn poll_editor_loads(&mut self) {
        if let Some(pending) = self.editing.take() {
            match pending.task.poll() {
                Polled::Running(_) => self.editing = Some(pending),
                Polled::Done(result) => {
                    self.message = None;
                    self.finish_open_editor(&pending.path, result);
                }
                Polled::Lost => self.error_box("Edit", "the file reader stopped".into()),
            }
        }
        if let Screen::Editor(e) = &mut self.screen
            && let Some(reload) = e.reload.take()
        {
            match reload.task.poll() {
                Polled::Running(_) => e.reload = Some(reload),
                Polled::Done(found) => {
                    e.finish_reload(found);
                    self.dirty = true;
                }
                Polled::Lost => e.set_notice("The re-read stopped"),
            }
        }
    }

    /// Cancels a pending editor read.
    pub(super) fn cancel_editor_load(&mut self) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        self.info("Cancelled");
        true
    }
}

impl EditorScreen {
    /// Re-reads the file as the next (or previous) encoding that decodes.
    /// Refused while there are unsaved changes, which the reload would
    /// discard.
    pub(super) fn reload_as(&mut self, back: bool) {
        if self.buf.is_modified() {
            self.set_notice("Save or undo your changes before changing the encoding");
            return;
        }
        if self.reload.is_some() {
            return;
        }
        let path = self.path.clone();
        let mut enc = self.buf.encoding();
        let task = Task::once("edit-reload", move || {
            for _ in 0..Encoding::ALL.len() {
                enc = enc.cycle(back);
                if let Ok(buf) = TextBuffer::open_as(&path, enc) {
                    return Some(buf);
                }
            }
            None
        });
        match task {
            Ok(task) => {
                self.reload = Some(Reload { task });
                self.set_notice("Re-reading…");
            }
            Err(err) => self.set_notice(&format!("Cannot re-read: {err}")),
        }
    }

    fn finish_reload(&mut self, found: Option<TextBuffer>) {
        match found {
            Some(buf) => {
                let label = buf.encoding().label();
                self.buf = buf;
                self.set_notice(&format!("Reloaded as {label}"));
                self.top = 0;
                self.left = 0;
                self.highlighter = self
                    .make_highlighter()
                    .filter(|_| self.highlighter.is_some());
            }
            None => self.set_notice("No other encoding fits this file"),
        }
    }
}
