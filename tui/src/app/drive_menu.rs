//! Alt+F1 / Alt+F2: the drive menu of the left or right panel (drive
//! letters on Windows, mounted filesystems elsewhere), listed on a worker
//! thread.

use super::App;
use super::nav::Overlay;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::drives::{self, Drive};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// State of the drive menu.
pub struct DriveMenu {
    /// The panel the chosen drive opens in.
    target: usize,
    /// Folder of that panel when the menu opened, for the initial cursor.
    from: PathBuf,
    drives: Vec<Drive>,
    cursor: usize,
    /// First visible row; maintained by rendering.
    pub scroll: usize,
    rx: Option<Receiver<Vec<Drive>>>,
}

impl DriveMenu {
    /// A menu for panel `target`, listing drives in the background.
    fn open(target: usize, from: PathBuf, home: Option<PathBuf>) -> DriveMenu {
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("farm-drives".into())
            .spawn(move || {
                let _ = tx.send(drives::list(home.as_deref()));
            });
        DriveMenu {
            target,
            from,
            drives: Vec::new(),
            cursor: 0,
            scroll: 0,
            rx: spawned.ok().map(|_| rx),
        }
    }

    /// The panel the menu is for: 0 left, 1 right.
    pub fn target(&self) -> usize {
        self.target
    }

    /// The listed drives (empty while they are being read).
    pub fn drives(&self) -> &[Drive] {
        &self.drives
    }

    /// Whether the list is still being read.
    pub fn loading(&self) -> bool {
        self.rx.is_some()
    }

    /// Highlighted entry.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Takes in the list once it is read. Returns whether it came.
    pub(super) fn poll(&mut self) -> bool {
        match self.rx.as_ref().map(Receiver::try_recv) {
            Some(Ok(list)) => self.set_drives(list),
            Some(Err(TryRecvError::Disconnected)) => {
                self.rx = None;
                true
            }
            _ => false,
        }
    }

    fn set_drives(&mut self, list: Vec<Drive>) -> bool {
        self.rx = None;
        self.cursor = drives::containing(&list, &self.from).unwrap_or(0);
        self.drives = list;
        true
    }

    /// The entry whose hotkey is `c` (any case), if any.
    fn by_hotkey(&self, c: char) -> Option<usize> {
        let c = c.to_ascii_lowercase();
        self.drives.iter().position(|d| d.hotkey == Some(c))
    }
}

impl App {
    /// Opens the drive menu for panel `target`.
    pub(super) fn open_drive_menu(&mut self, target: usize) {
        let from = self.panels[target].host_dir().to_path_buf();
        let menu = DriveMenu::open(target, from, self.home.clone());
        self.nav.overlay = Some(Overlay::Drives(menu));
    }

    pub(super) fn drive_menu_key(&mut self, key: KeyEvent) {
        let Some(Overlay::Drives(menu)) = self.nav.overlay.as_mut() else {
            return;
        };
        let last = menu.drives.len().saturating_sub(1);
        let pick = match key.code {
            KeyCode::Esc | KeyCode::F(10) => {
                self.nav.overlay = None;
                return;
            }
            KeyCode::Up => {
                menu.cursor = menu.cursor.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                menu.cursor = (menu.cursor + 1).min(last);
                None
            }
            KeyCode::Home | KeyCode::PageUp => {
                menu.cursor = 0;
                None
            }
            KeyCode::End | KeyCode::PageDown => {
                menu.cursor = last;
                None
            }
            // Alt+F1 / Alt+F2 again switch the menu to the other panel.
            KeyCode::F(n @ (1 | 2)) if key.modifiers.contains(KeyModifiers::ALT) => {
                menu.target = usize::from(n - 1);
                None
            }
            KeyCode::Enter => Some(menu.cursor),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => menu.by_hotkey(c),
            _ => None,
        };
        let Some(at) = pick else {
            return;
        };
        let Some(drive) = menu.drives.get(at) else {
            return;
        };
        let (target, path) = (menu.target, drive.path.clone());
        self.nav.overlay = None;
        self.open_drive(target, &path);
    }

    /// Makes panel `target` active and changes it to `path`.
    fn open_drive(&mut self, target: usize, path: &Path) {
        self.active = target;
        self.go_to_dir(path, "Drive", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(path: &str, hotkey: char) -> Drive {
        Drive {
            path: PathBuf::from(path),
            label: path.to_owned(),
            detail: String::new(),
            hotkey: Some(hotkey),
        }
    }

    #[test]
    fn cursor_starts_on_the_panels_drive_and_hotkeys_ignore_case() {
        let (_tx, rx) = mpsc::channel();
        let mut menu = DriveMenu {
            target: 1,
            from: PathBuf::from("/mnt/usb/photos"),
            drives: Vec::new(),
            cursor: 0,
            scroll: 0,
            rx: Some(rx),
        };
        assert!(menu.loading());
        menu.set_drives(vec![
            drive("/", '1'),
            drive("/mnt/usb", '2'),
            drive("C:\\", 'c'),
        ]);
        assert!(!menu.loading());
        assert_eq!(menu.cursor(), 1);
        assert_eq!(menu.by_hotkey('C'), Some(2));
        assert_eq!(menu.by_hotkey('1'), Some(0));
        assert_eq!(menu.by_hotkey('x'), None);
    }
}
