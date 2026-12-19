//! Documents (PDF, Word, Excel, PowerPoint, OpenDocument) in F3 and quick
//! view: their text is extracted on a worker thread and shown like any
//! text file.

use super::App;
use super::tools::task::{Polled, Task};
use farm_core::docs;
use std::io;
use std::path::{Path, PathBuf};

/// Text being extracted in the background.
pub struct DocJob {
    path: PathBuf,
    task: Option<Task<(), io::Result<String>>>,
}

/// What a finished job produced.
pub enum DocResult {
    /// Still working.
    Pending,
    /// The extracted text.
    Text(String),
    /// Extraction failed.
    Failed(String),
}

impl DocJob {
    /// Starts extracting the text of `path`.
    pub fn start(path: PathBuf) -> DocJob {
        let p = path.clone();
        let task = Task::once("doc-extract", move || docs::extract_text(&p)).ok();
        DocJob { path, task }
    }

    /// The document.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes the result if it arrived.
    pub fn poll(&mut self) -> DocResult {
        match self.task.as_ref().map(Task::poll) {
            Some(Polled::Done(Ok(text))) => DocResult::Text(text),
            Some(Polled::Done(Err(err))) => DocResult::Failed(err.to_string()),
            Some(Polled::Running(_)) => DocResult::Pending,
            Some(Polled::Lost) | None => DocResult::Failed("extraction stopped".into()),
        }
    }
}

impl App {
    /// F3 on a document: extracts its text, then opens the viewer on it.
    pub(super) fn open_document(&mut self, path: PathBuf) {
        self.info(format!(
            "Extracting text from {}…",
            path.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        ));
        self.doc_job = Some(DocJob::start(path));
    }

    /// Opens the viewer when the extraction in progress finishes.
    pub(super) fn poll_document(&mut self) {
        let Some(job) = self.doc_job.as_mut() else {
            return;
        };
        let result = job.poll();
        if matches!(result, DocResult::Pending) {
            return;
        }
        let original = job.path().to_path_buf();
        self.doc_job = None;
        self.dirty = true;
        match result {
            DocResult::Text(text) => match self.doc_cache.store(&original, &text) {
                Ok(tmp) => self.open_viewer_as(tmp, original),
                Err(err) => self.error_box("View", format!("{}: {err}", original.display())),
            },
            DocResult::Failed(err) => {
                self.error_box("View", format!("{}: {err}", original.display()));
            }
            DocResult::Pending => {}
        }
    }
}
