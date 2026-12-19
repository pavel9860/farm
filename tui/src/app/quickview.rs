//! Ctrl+Q quick view: the inactive panel previews the active panel's
//! cursor entry: text (highlighted), images, or a folder summary.

use super::App;
use super::docview::{DocJob, DocResult};
use super::preview::{ImagePreview, is_image};
use super::tools::task::{Polled, Task};
use crate::graphics;
use crate::theme::ColorMode;
use farm_core::config::ImagePreview as ImageMode;
use farm_core::docs::{DocCache, is_document};
use farm_core::viewer::FileViewer;
use ratatui_image::picker::{Picker, ProtocolType};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What the quick-view panel shows.
pub enum QuickViewContent {
    /// Nothing to show (empty panel or the parent row).
    Empty,
    /// A file, open in a viewer.
    File(Box<FileViewer>),
    /// An image.
    Image(Box<ImagePreview>),
    /// A document whose text is being extracted.
    Extracting(DocJob),
    /// A directory being counted on a worker.
    Summarizing(Task<(), io::Result<(u64, u64)>>),
    /// A directory: number of direct children and their total file size.
    Dir {
        /// Number of entries directly inside.
        items: u64,
        /// Total size of the regular files directly inside.
        bytes: u64,
    },
    /// The entry could not be read.
    Error(String),
}

/// The settings quick view follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewOptions {
    /// Highlight text files.
    pub syntax: bool,
    /// Largest file highlighted.
    pub syntax_max: u64,
    /// How images are shown.
    pub images: ImageMode,
    /// The terminal's colours (half blocks need colour).
    pub color: ColorMode,
}

/// Quick-view state, cached for the entry it was built for.
pub struct QuickView {
    path: Option<PathBuf>,
    content: QuickViewContent,
    options: PreviewOptions,
    /// The image picker, chosen the first time an image is shown.
    picker: Option<Option<Picker>>,
    docs: DocCache,
}

impl QuickView {
    /// Quick view with `options`.
    pub fn new(options: PreviewOptions) -> QuickView {
        QuickView {
            path: None,
            content: QuickViewContent::Empty,
            options,
            picker: None,
            docs: DocCache::new(),
        }
    }

    /// Drops the cached preview so it is rebuilt from disk.
    pub fn invalidate(&mut self) {
        self.path = None;
        self.content = QuickViewContent::Empty;
    }

    /// Shows `content` for `path` until the target changes.
    pub(super) fn show(&mut self, path: PathBuf, content: QuickViewContent) {
        self.path = Some(path);
        self.content = content;
    }

    /// The settings in effect.
    pub fn options(&self) -> PreviewOptions {
        self.options
    }

    /// The entry previewed.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Applies new settings; the preview is rebuilt if they changed.
    pub fn set_options(&mut self, options: PreviewOptions) {
        if options != self.options {
            if options.images != self.options.images {
                self.picker = None;
            }
            self.options = options;
            self.invalidate();
        }
    }

    /// Takes finished background work (highlighted rows, decoded or
    /// encoded images). Returns whether the panel should be redrawn.
    pub fn poll(&mut self) -> bool {
        if let QuickViewContent::Extracting(job) = &mut self.content {
            let result = job.poll();
            let original = job.path().to_path_buf();
            match result {
                DocResult::Pending => return false,
                DocResult::Text(text) => {
                    self.content = match self.docs.store(&original, &text) {
                        Ok(tmp) => self.open_text(&tmp),
                        Err(err) => QuickViewContent::Error(err.to_string()),
                    };
                }
                DocResult::Failed(err) => self.content = QuickViewContent::Error(err),
            }
            return true;
        }
        if let QuickViewContent::Summarizing(task) = &self.content {
            self.content = match task.poll() {
                Polled::Running(_) => return false,
                Polled::Done(Ok((items, bytes))) => QuickViewContent::Dir { items, bytes },
                Polled::Done(Err(err)) => QuickViewContent::Error(err.to_string()),
                Polled::Lost => QuickViewContent::Error("could not read the folder".into()),
            };
            return true;
        }
        match &mut self.content {
            QuickViewContent::File(v) => v.poll_syntax(),
            QuickViewContent::Image(i) => i.poll(),
            _ => false,
        }
    }

    /// The picker for images, or `None` when images are not shown.
    fn picker(&mut self) -> Option<Picker> {
        let options = self.options;
        self.picker
            .get_or_insert_with(|| {
                let picker = graphics::picker(
                    options.images,
                    |k| std::env::var(k).ok(),
                    graphics::cell_size(),
                )?;
                let mono = options.color == ColorMode::Monochrome;
                (!(mono && picker.protocol_type() == ProtocolType::Halfblocks)).then_some(picker)
            })
            .clone()
    }

    /// Preview of a regular file on disk: an image, or text with syntax
    /// highlighting as configured.
    pub(super) fn open_file(&mut self, path: &Path) -> QuickViewContent {
        if is_image(path)
            && let Some(picker) = self.picker()
        {
            return QuickViewContent::Image(Box::new(ImagePreview::start(
                path.to_path_buf(),
                picker,
            )));
        }
        if is_document(path) {
            return QuickViewContent::Extracting(DocJob::start(path.to_path_buf()));
        }
        self.open_text(path)
    }

    fn open_text(&mut self, path: &Path) -> QuickViewContent {
        match FileViewer::open(path) {
            Ok(mut viewer) => {
                // A highlighter that cannot start leaves the text plain.
                let _ = viewer.set_syntax(self.options.syntax, self.options.syntax_max);
                QuickViewContent::File(Box::new(viewer))
            }
            Err(err) => QuickViewContent::Error(err.to_string()),
        }
    }

    /// Whether the preview is still being counted or extracted.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.content,
            QuickViewContent::Summarizing(_) | QuickViewContent::Extracting(_)
        )
    }

    /// The preview, rebuilt if `target` differs from the cached entry.
    pub fn content_for(&mut self, target: Option<(&Path, bool)>) -> &mut QuickViewContent {
        let wanted = target.map(|(p, _)| p);
        if wanted != self.path.as_deref() {
            self.path = wanted.map(Path::to_path_buf);
            self.content = match target {
                None => QuickViewContent::Empty,
                Some((path, true)) => {
                    let dir = path.to_path_buf();
                    match Task::once("dir-summary", move || dir_summary(&dir)) {
                        Ok(task) => QuickViewContent::Summarizing(task),
                        Err(err) => QuickViewContent::Error(err.to_string()),
                    }
                }
                Some((path, false)) => self.open_file(path),
            };
        }
        &mut self.content
    }
}

/// Number of direct children of `dir` and the total size of the regular
/// files among them (one level, not recursive).
pub fn dir_summary(dir: &Path) -> io::Result<(u64, u64)> {
    let mut items = 0;
    let mut bytes = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        items += 1;
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            bytes += meta.len();
        }
    }
    Ok((items, bytes))
}

impl App {
    /// The settings quick view follows now.
    fn preview_options(&self) -> PreviewOptions {
        let cfg = &self.settings.config;
        PreviewOptions {
            syntax: cfg.viewer.syntax,
            syntax_max: cfg.viewer.syntax_max_size,
            images: cfg.preview.images,
            color: self.color,
        }
    }

    pub(super) fn toggle_quick_view(&mut self) {
        self.quick_view = match self.quick_view {
            Some(_) => None,
            None => Some(QuickView::new(self.preview_options())),
        };
    }

    /// Keeps quick view's settings current and takes its finished
    /// background work.
    pub(super) fn poll_quick_view(&mut self) {
        let options = self.preview_options();
        if let Some(qv) = self.quick_view.as_mut() {
            qv.set_options(options);
            self.dirty |= qv.poll();
        }
    }

    /// The entry the quick view should show: the active panel's cursor
    /// entry and whether it is a directory.
    pub fn quick_view_target(&self) -> Option<(PathBuf, bool)> {
        self.active_panel()
            .cursor_entry()
            .filter(|e| !e.is_parent)
            .map(|e| (e.path.clone(), e.is_dir()))
    }
}
