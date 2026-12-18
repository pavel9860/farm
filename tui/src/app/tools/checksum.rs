//! Checksums of the targets (computed on a worker, then listed, copied to
//! the command line or saved as a `sha256sum`-format file) and
//! verification of a checksum file.

use super::task::{Polled, Task};
use super::{Tool, ToolForm, target_entries};
use crate::app::App;
use crate::app::dialog::{Control, Dialog, Form, FormKind};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::checksum::{
    Algorithm, ChecksumLine, VerifyStatus, format_line, hash_file, parse_checksum_file, verify,
};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

/// The checksum of one file, or why it could not be computed.
pub type ChecksumResult = (OsString, Result<String, String>);

/// Bytes hashed so far and the file being hashed.
#[derive(Debug, Clone, Copy, Default)]
pub struct HashProgress {
    /// Index of the current file.
    pub file: usize,
    /// Bytes hashed over all files.
    pub bytes: u64,
}

/// Where a checksum run is.
pub enum ChecksumPhase {
    /// Hashing.
    Running {
        /// The worker.
        task: Task<HashProgress, Option<Vec<ChecksumResult>>>,
        /// Latest progress.
        progress: HashProgress,
    },
    /// Finished; the results and the highlighted row.
    Done {
        /// One row per file.
        results: Vec<ChecksumResult>,
        /// Highlighted row.
        cursor: usize,
    },
}

/// The checksum tool.
pub struct ChecksumTool {
    /// The algorithm.
    pub algorithm: Algorithm,
    /// Directory of the files.
    pub dir: PathBuf,
    /// Number of files.
    pub files: usize,
    /// Their total size.
    pub total: u64,
    /// Directories among the targets, which are skipped.
    pub skipped_dirs: usize,
    /// Progress or results.
    pub phase: ChecksumPhase,
}

/// Outcome of verifying a checksum file.
pub type Verified = io::Result<(Vec<(ChecksumLine, VerifyStatus)>, usize)>;

/// Where a verification is.
pub enum VerifyPhase {
    /// Verifying; bytes read so far.
    Running {
        /// The worker.
        task: Task<u64, Verified>,
        /// Bytes read so far.
        bytes: u64,
    },
    /// Finished.
    Done {
        /// Each listed file with its status.
        lines: Vec<(ChecksumLine, VerifyStatus)>,
        /// Lines that were not checksum entries.
        malformed: usize,
        /// Highlighted row.
        cursor: usize,
    },
}

/// The checksum-file verification tool.
pub struct VerifyTool {
    /// Name of the checksum file.
    pub file: OsString,
    /// Its algorithm.
    pub algorithm: Algorithm,
    /// Progress or results.
    pub phase: VerifyPhase,
}

/// Moves a list cursor by a navigation key; returns whether it was one.
fn navigate(cursor: &mut usize, len: usize, key: &KeyEvent, page: usize) -> bool {
    let last = len.saturating_sub(1);
    match key.code {
        KeyCode::Up => *cursor = cursor.saturating_sub(1),
        KeyCode::Down => *cursor = (*cursor + 1).min(last),
        KeyCode::PageUp => *cursor = cursor.saturating_sub(page),
        KeyCode::PageDown => *cursor = (*cursor + page).min(last),
        KeyCode::Home => *cursor = 0,
        KeyCode::End => *cursor = last,
        _ => return false,
    }
    true
}

impl App {
    fn list_page(&self) -> usize {
        usize::from(self.size.1.saturating_sub(8)).max(1)
    }

    pub(super) fn checksum_dialog(&mut self) {
        if target_entries(self.active_panel()).is_empty() {
            return;
        }
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::Tool(ToolForm::Checksum),
            "Checksum",
            vec![Control::Choice {
                label: "Algorithm:".into(),
                options: Algorithm::ALL.iter().map(|a| a.name()).collect(),
                index: 0,
            }],
        )));
    }

    pub(super) fn submit_checksum_form(&mut self, form: &Form) {
        let algorithm = Algorithm::ALL[form.choice(0) % Algorithm::ALL.len()];
        let panel = self.active_panel();
        let targets = target_entries(panel);
        let skipped_dirs = targets.iter().filter(|e| e.is_dir()).count();
        let files: Vec<(PathBuf, u64)> = targets
            .iter()
            .filter(|e| !e.is_dir())
            .map(|e| (e.path.clone(), e.size))
            .collect();
        if files.is_empty() {
            self.error("Checksum: no files among the targets");
            return;
        }
        let dir = panel.cwd().to_path_buf();
        let total = files.iter().map(|f| f.1).sum();
        let count = files.len();
        let task = Task::spawn("checksum", move |cancel, report| {
            let mut progress = HashProgress::default();
            let mut results = Vec::with_capacity(files.len());
            for (i, (path, _)) in files.iter().enumerate() {
                progress.file = i;
                let mut on_chunk = |n| {
                    progress.bytes += n;
                    report(progress);
                };
                let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
                match hash_file(path, algorithm, cancel, &mut on_chunk) {
                    Ok(hex) => results.push((name, Ok(hex))),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return None,
                    Err(e) => results.push((name, Err(e.to_string()))),
                }
            }
            Some(results)
        });
        match task {
            Ok(task) => {
                self.tool = Some(Tool::Checksum(ChecksumTool {
                    algorithm,
                    dir,
                    files: count,
                    total,
                    skipped_dirs,
                    phase: ChecksumPhase::Running {
                        task,
                        progress: HashProgress::default(),
                    },
                }));
            }
            Err(err) => self.error(format!("Cannot start hashing: {err}")),
        }
    }

    pub(super) fn poll_checksum(&mut self, tool: &mut ChecksumTool) -> bool {
        let ChecksumPhase::Running { task, progress } = &mut tool.phase else {
            return true;
        };
        self.dirty = true;
        match task.poll() {
            Polled::Running(Some(p)) => *progress = p,
            Polled::Running(None) => {}
            Polled::Done(Some(results)) => tool.phase = ChecksumPhase::Done { results, cursor: 0 },
            Polled::Done(None) => return false,
            Polled::Lost => {
                self.error("Checksum: the worker stopped unexpectedly");
                return false;
            }
        }
        true
    }

    pub(super) fn checksum_key(&mut self, tool: &mut ChecksumTool, key: KeyEvent) -> bool {
        let page = self.list_page();
        let ChecksumPhase::Done { results, cursor } = &mut tool.phase else {
            return key.code != KeyCode::Esc;
        };
        if navigate(cursor, results.len(), &key, page) {
            return true;
        }
        match key.code {
            KeyCode::Esc => false,
            KeyCode::Enter => {
                if let Some((_, Ok(hex))) = results.get(*cursor) {
                    self.command.insert_str(hex);
                }
                false
            }
            KeyCode::F(2) => {
                let name = match results.as_slice() {
                    [(one, _)] => one.to_string_lossy().into_owned(),
                    _ => tool
                        .dir
                        .file_name()
                        .map_or_else(|| "checksums".into(), |n| n.to_string_lossy().into_owned()),
                };
                let file = format!("{name}.{}", tool.algorithm.extension());
                self.dialog = Some(Dialog::Form(Form::new(
                    FormKind::Tool(ToolForm::SaveChecksums),
                    "Save checksums",
                    vec![Control::text("Save as (in the panel's folder):", &file)],
                )));
                true
            }
            _ => true,
        }
    }

    /// Writes the finished checksum results to `name` in their directory;
    /// never replaces an existing file.
    pub(super) fn save_checksums(&mut self, name: &str) {
        let Some(Tool::Checksum(tool)) = &self.tool else {
            return;
        };
        let ChecksumPhase::Done { results, .. } = &tool.phase else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let path = tool.dir.join(name);
        let text: Vec<u8> = results
            .iter()
            .filter_map(|(file, hex)| hex.as_ref().ok().map(|h| format_line(h, file)))
            .flatten()
            .collect();
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(&text));
        match written {
            Ok(()) => {
                self.tool = None;
                let a = self.active;
                self.refresh_panel(a);
                if let Some(file) = path.file_name() {
                    self.panels[a].select_name(file);
                }
                self.info(format!("Saved {}", path.display()));
            }
            Err(err) => self.error_box("Save checksums", format!("{}: {err}", path.display())),
        }
    }

    /// Verifies the checksum file under the cursor.
    pub(super) fn start_verify(&mut self) {
        let panel = self.active_panel();
        let Some(entry) = panel.cursor_entry().filter(|e| !e.is_parent && !e.is_dir()) else {
            return;
        };
        let Some(algorithm) = Algorithm::of_checksum_file(&entry.file_name) else {
            self.error("Put the cursor on a .sha256, .sha1, .md5 or .b3 file to verify it");
            return;
        };
        let path = entry.path.clone();
        let file = entry.file_name.clone();
        let dir = panel.cwd().to_path_buf();
        let task = Task::spawn("verify", move |cancel, report| -> Verified {
            let (lines, malformed) = parse_checksum_file(&fs::read(&path)?);
            let mut done = 0;
            let status = verify(&dir, &lines, algorithm, cancel, &mut |n| {
                done += n;
                report(done);
            })?;
            Ok((lines.into_iter().zip(status).collect(), malformed))
        });
        match task {
            Ok(task) => {
                self.tool = Some(Tool::Verify(VerifyTool {
                    file,
                    algorithm,
                    phase: VerifyPhase::Running { task, bytes: 0 },
                }));
            }
            Err(err) => self.error(format!("Cannot start verifying: {err}")),
        }
    }

    pub(super) fn poll_verify(&mut self, tool: &mut VerifyTool) -> bool {
        let VerifyPhase::Running { task, bytes } = &mut tool.phase else {
            return true;
        };
        self.dirty = true;
        match task.poll() {
            Polled::Running(Some(b)) => *bytes = b,
            Polled::Running(None) => {}
            Polled::Done(Ok((lines, malformed))) => {
                tool.phase = VerifyPhase::Done {
                    lines,
                    malformed,
                    cursor: 0,
                };
            }
            Polled::Done(Err(err)) => {
                if err.kind() != io::ErrorKind::Interrupted {
                    self.error(format!("Verify: {err}"));
                }
                return false;
            }
            Polled::Lost => {
                self.error("Verify: the worker stopped unexpectedly");
                return false;
            }
        }
        true
    }

    pub(super) fn verify_key(&mut self, tool: &mut VerifyTool, key: KeyEvent) -> bool {
        let page = self.list_page();
        if let VerifyPhase::Done { lines, cursor, .. } = &mut tool.phase
            && navigate(cursor, lines.len(), &key, page)
        {
            return true;
        }
        !matches!(key.code, KeyCode::Esc | KeyCode::Enter)
    }
}
