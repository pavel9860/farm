//! F3 on an image: the picture fills the screen; Space/Right and
//! Backspace/Left step through the other images in the folder.

use super::preview::{ImagePreview, is_image};
use super::{App, Screen};
use crate::graphics;
use crate::theme::ColorMode;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui_image::picker::{Picker, ProtocolType};
use std::path::{Path, PathBuf};

/// State of the image screen.
pub struct ImageScreen {
    pub(crate) preview: ImagePreview,
    path: PathBuf,
    /// `(position, count)` among the images of the folder.
    place: (usize, usize),
}

impl ImageScreen {
    /// The file shown.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 1-based position among the folder's images, and how many there are.
    pub fn place(&self) -> (usize, usize) {
        self.place
    }
}

impl App {
    fn image_picker(&mut self) -> Option<Picker> {
        let mode = self.settings.config.preview.images;
        let mono = self.color == ColorMode::Monochrome;
        self.picker
            .get_or_insert_with(|| {
                let picker = graphics::terminal_picker(mode)?;
                (!(mono && picker.protocol_type() == ProtocolType::Halfblocks)).then_some(picker)
            })
            .clone()
    }

    /// Whether `path` is a local image the terminal could only show as
    /// coarse blocks while the desktop has a proper viewer.
    pub(super) fn image_wants_desktop_viewer(&mut self, path: &Path) -> bool {
        let mode = self.settings.config.preview.images;
        is_image(path)
            && self.active_panel().is_plain_local()
            && self.image_picker().is_some_and(|p| {
                graphics::prefers_external_viewer(mode, p.protocol_type(), |k| {
                    std::env::var(k).ok()
                })
            })
    }

    /// The images next to the cursor entry, as paths.
    fn folder_images(&self) -> Vec<PathBuf> {
        self.active_panel()
            .entries()
            .filter(|e| !e.is_dir() && !e.is_parent && is_image(&e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    /// Shows `path` full screen. Returns false when images are switched
    /// off (the caller falls back to the text viewer).
    pub(super) fn open_image(&mut self, path: &Path) -> bool {
        let Some(picker) = self.image_picker() else {
            return false;
        };
        let all = self.folder_images();
        let pos = all.iter().position(|p| p == path).unwrap_or(0);
        self.screen = Screen::Image(Box::new(ImageScreen {
            preview: ImagePreview::start(path.to_path_buf(), picker),
            path: path.to_path_buf(),
            place: (pos + 1, all.len().max(1)),
        }));
        true
    }

    fn step_image(&mut self, delta: isize) {
        let Screen::Image(img) = &self.screen else {
            return;
        };
        let all = self.folder_images();
        let Some(pos) = all.iter().position(|p| p == img.path()) else {
            return;
        };
        let n = all.len() as isize;
        let next = (pos as isize + delta).rem_euclid(n) as usize;
        let path = all[next].clone();
        self.open_image(&path);
    }

    pub(super) fn image_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::F(3) | KeyCode::F(10) | KeyCode::Char('q') => {
                self.screen = Screen::Panels;
            }
            KeyCode::Right | KeyCode::Down | KeyCode::PageDown | KeyCode::Char(' ') => {
                self.step_image(1);
            }
            KeyCode::Left | KeyCode::Up | KeyCode::PageUp | KeyCode::Backspace => {
                self.step_image(-1);
            }
            KeyCode::Home => self.step_image(-(isize::MAX / 2)),
            _ => {}
        }
    }
}
