//! Bulk rename through `$EDITOR`: the targets' names go to a temporary
//! file, the editor runs (an [`Effect::Edit`]), and when the terminal
//! comes back the edited names open in the rename preview.

use super::Tool;
use super::rename::RenameDialog;
use crate::app::App;
use crate::event::Effect;
use farm_core::rename::{RenameSource, names_to_text, parse_edited};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// An editor rename waiting for the editor to return.
pub struct EditorRename {
    /// The temporary file being edited.
    pub file: PathBuf,
    sources: Vec<RenameSource>,
    cursor: Option<PathBuf>,
}

/// Creates a new private file in the temporary directory holding `text`.
fn temp_file(text: &[u8]) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir();
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("farm-rename-{}-{n}.txt", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(text) {
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// Reads and removes the edited file.
fn take_file(path: &Path) -> io::Result<Vec<u8>> {
    let text = fs::read(path);
    let _ = fs::remove_file(path);
    text
}

impl App {
    /// Writes the targets' names to a temporary file and opens it in the
    /// editor.
    pub(super) fn start_editor_rename(&mut self, fx: &mut Vec<Effect>) {
        let (sources, cursor) = self.rename_targets();
        if sources.is_empty() {
            return;
        }
        let names = sources.iter().filter_map(|s| s.path.file_name());
        let written = names_to_text(names)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                temp_file(&text).map_err(|e| format!("Cannot write a temporary file: {e}"))
            });
        match written {
            Ok(file) => {
                fx.push(Effect::Edit {
                    path: file.clone(),
                    cwd: self.active_panel().cwd().to_path_buf(),
                });
                self.tool = Some(Tool::EditorRename(EditorRename {
                    file,
                    sources,
                    cursor,
                }));
            }
            Err(message) => self.error_box("Rename in editor", message),
        }
    }

    /// The terminal is back: if the editor was editing names, read them
    /// and open the preview.
    pub(in crate::app) fn tools_resumed(&mut self) {
        let pending = match self.tool.take() {
            Some(Tool::EditorRename(pending)) => pending,
            other => {
                self.tool = other;
                return;
            }
        };
        let parsed = take_file(&pending.file)
            .map_err(|e| format!("Cannot read the edited names: {e}"))
            .and_then(|text| parse_edited(&text, pending.sources.len()).map_err(|e| e.to_string()));
        let names: Vec<OsString> = match parsed {
            Ok(names) => names,
            Err(message) => {
                self.error_box("Rename in editor", message);
                return;
            }
        };
        let existing: HashSet<OsString> = self.panel_names(self.active);
        let dialog = RenameDialog::with_names(pending.sources, names, existing, pending.cursor);
        if dialog.plan().changes().next().is_none() {
            self.info("No names were changed");
            return;
        }
        self.tool = Some(Tool::Rename(Box::new(dialog)));
    }
}
