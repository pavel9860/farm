//! Documents (PDF, Word, Excel, PowerPoint, OpenDocument) in F3 and quick
//! view: their text is extracted on a worker thread and shown like any
//! text file.

use super::App;
use farm_core::docs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Text being extracted in the background.
pub struct DocJob {
    path: PathBuf,
    rx: Receiver<io::Result<String>>,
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
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(docs::extract_text(&p));
        });
        DocJob { path, rx }
    }

    /// The document.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes the result if it arrived.
    pub fn poll(&mut self) -> DocResult {
        match self.rx.try_recv() {
            Ok(Ok(text)) => DocResult::Text(text),
            Ok(Err(err)) => DocResult::Failed(err.to_string()),
            Err(TryRecvError::Empty) => DocResult::Pending,
            Err(TryRecvError::Disconnected) => DocResult::Failed("extraction stopped".into()),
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
