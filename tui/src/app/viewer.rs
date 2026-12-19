//! The F3 viewer screen: a [`FileViewer`] plus search and follow state.

use super::dialog::{Control, Dialog, Form, FormKind};
use super::{App, Screen};
use crate::editor_keymap::ViewerAction;
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::viewer::{Direction, FileViewer, SearchOutcome, SearchQuery, SearchTask};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often follow mode re-reads the file.
const FOLLOW_INTERVAL: Duration = Duration::from_millis(500);

/// State of the viewer screen.
pub struct ViewerScreen {
    viewer: FileViewer,
    path: PathBuf,
    query: Option<SearchQuery>,
    /// The search running in the background, if any.
    search: Option<SearchTask>,
    notice: Option<String>,
    last_reload: Instant,
}

impl ViewerScreen {
    /// Opens `path`.
    pub fn open(path: &Path) -> io::Result<ViewerScreen> {
        Ok(ViewerScreen {
            viewer: FileViewer::open(path)?,
            path: path.to_path_buf(),
            query: None,
            search: None,
            notice: None,
            last_reload: Instant::now(),
        })
    }

    /// The underlying viewer.
    pub fn viewer(&self) -> &FileViewer {
        &self.viewer
    }

    /// The underlying viewer, for rendering.
    pub fn viewer_mut(&mut self) -> &mut FileViewer {
        &mut self.viewer
    }

    /// The file being viewed.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A transient notice (search wrapped, not found, I/O error).
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Whether a search is running.
    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// The status-line text: search progress while searching, else the
    /// notice.
    pub fn status(&self) -> Option<String> {
        match &self.search {
            Some(task) => Some(format!(
                "searching… {}%  (Esc stops)",
                (task.progress() * 100.0).floor() as u8
            )),
            None => self.notice.clone(),
        }
    }

    /// Applies a finished search and re-reads the file in follow mode.
    /// Returns whether anything shown changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let searching = self.poll_search();
        let styled = self.viewer.poll_syntax();
        self.follow_tick(now) || searching || styled
    }

    /// Takes the search outcome if it arrived. Returns whether a search
    /// ran, so its progress is redrawn.
    fn poll_search(&mut self) -> bool {
        let Some(task) = self.search.as_mut() else {
            return false;
        };
        if let Some(outcome) = task.poll() {
            self.search = None;
            self.finish_search(outcome);
        }
        true
    }

    fn finish_search(&mut self, outcome: SearchOutcome) {
        let text = self.query.as_ref().map_or("", |q| q.text.as_str());
        self.notice = match outcome {
            Ok(Some(hit)) => match self.viewer.apply_hit(&hit) {
                Err(err) => Some(err.to_string()),
                Ok(()) if hit.wrapped => Some("Search wrapped around".into()),
                Ok(()) => None,
            },
            Ok(None) => Some(format!("Not found: {text}")),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => Some("Search stopped".into()),
            Err(err) => Some(err.to_string()),
        };
    }

    /// Stops the running search, if any. Returns whether there was one.
    fn stop_search(&mut self) -> bool {
        let Some(task) = self.search.take() else {
            return false;
        };
        task.cancel();
        self.notice = Some("Search stopped".into());
        true
    }

    fn follow_tick(&mut self, now: Instant) -> bool {
        if !self.viewer.follow()
            || now.saturating_duration_since(self.last_reload) < FOLLOW_INTERVAL
        {
            return false;
        }
        self.last_reload = now;
        let result = self.viewer.reload();
        self.report(result);
        true
    }

    fn report(&mut self, result: io::Result<()>) {
        if let Err(err) = result {
            self.notice = Some(err.to_string());
        }
    }

    fn search_form(&self) -> Form {
        let last = self.query.clone().unwrap_or_default();
        Form::new(
            FormKind::ViewerSearch,
            "Search",
            vec![
                Control::text("Search for:", &last.text),
                Control::Check {
                    label: "Case sensitive".into(),
                    checked: last.case_sensitive,
                },
                Control::Check {
                    label: "Whole words".into(),
                    checked: last.whole_words,
                },
            ],
        )
    }

    /// Runs a forward search for the query entered in `form`.
    pub fn search_from_form(&mut self, form: &Form) {
        if form.text(0).is_empty() {
            return;
        }
        self.query = Some(SearchQuery {
            text: form.text(0).to_owned(),
            case_sensitive: form.checked(0),
            whole_words: form.checked(1),
            hex_bytes: None,
        });
        self.search(Direction::Forward);
    }

    /// Starts a search in the background, replacing a running one.
    fn search(&mut self, direction: Direction) {
        let Some(query) = self.query.clone() else {
            self.notice = Some("No search yet (F7)".into());
            return;
        };
        self.search = None;
        match self.viewer.search_task(&query, direction) {
            Ok(task) => self.search = Some(task),
            Err(err) => self.notice = Some(err.to_string()),
        }
        self.poll_search();
    }
}

impl App {
    /// Rows of the viewer's text area for the current terminal size.
    pub(crate) fn viewer_rows(&self) -> u16 {
        self.size.1.saturating_sub(2)
    }

    /// Opens the viewer screen on `path`.
    pub(super) fn open_viewer(&mut self, path: PathBuf) {
        if super::preview::is_image(&path) && self.open_image(&path) {
            return;
        }
        if farm_core::docs::is_document(&path) {
            self.open_document(path);
        } else {
            self.open_viewer_as(path.clone(), path);
        }
    }

    /// Opens the viewer on the file `real`, titled as `shown`.
    pub(super) fn open_viewer_as(&mut self, real: PathBuf, shown: PathBuf) {
        let path = real;
        match ViewerScreen::open(&path) {
            Ok(mut screen) => {
                screen.path = shown;
                let cfg = &self.settings.config.viewer;
                let styled = screen.viewer.set_syntax(cfg.syntax, cfg.syntax_max_size);
                screen.report(styled);
                let rows = self.viewer_rows();
                let width = self.size.0;
                let primed = screen.viewer.visible(rows, width).map(drop);
                screen.report(primed);
                self.screen = Screen::Viewer(Box::new(screen));
            }
            Err(err) => self.error_box("View", format!("{}: {err}", path.display())),
        }
    }

    /// Runs a keymap command of the viewer.
    fn run_viewer_action(&mut self, action: ViewerAction) {
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        match action {
            ViewerAction::Quit => {
                let was_diff = v.path.to_string_lossy().starts_with("diff: ");
                self.screen = Screen::Panels;
                if was_diff {
                    self.reopen_changes();
                } else {
                    self.safety.back = None;
                }
            }
            ViewerAction::ToggleWrap => {
                let result = v.viewer.toggle_wrap();
                v.report(result);
            }
            ViewerAction::ToggleHex => {
                let result = v.viewer.toggle_hex();
                v.report(result);
            }
            ViewerAction::ToggleSyntax => {
                let result = v.viewer.toggle_syntax();
                v.report(result);
            }
            ViewerAction::Follow => toggle_follow(v),
            ViewerAction::Find => self.dialog = Some(Dialog::Form(v.search_form())),
            ViewerAction::FindNext => v.search(Direction::Forward),
            ViewerAction::FindPrevious => v.search(Direction::Backward),
        }
    }

    pub(super) fn viewer_key(&mut self, key: KeyEvent) {
        let rows = self.viewer_rows();
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        let mods = key.modifiers;
        let none = mods.is_empty();
        if key.code == KeyCode::Esc && v.stop_search() {
            return;
        }
        v.notice = None;
        let navigate = |v: &mut ViewerScreen, f: &dyn Fn(&mut FileViewer) -> io::Result<()>| {
            v.viewer.clear_match();
            let result = f(&mut v.viewer);
            v.report(result);
        };
        if let Some(action) = self.settings.viewer_keymap.resolve(&key) {
            self.run_viewer_action(action);
            return;
        }
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        match key.code {
            KeyCode::Up => navigate(v, &|w| w.scroll_lines(-1)),
            KeyCode::Down => navigate(v, &|w| w.scroll_lines(1)),
            KeyCode::PageUp => navigate(v, &|w| w.page(-1, rows)),
            KeyCode::PageDown => navigate(v, &|w| w.page(1, rows)),
            KeyCode::Home => navigate(v, &|w| {
                w.home();
                Ok(())
            }),
            KeyCode::End => navigate(v, &|w| w.end(rows)),
            KeyCode::Left => v.viewer.scroll_cols(if none { -1 } else { -20 }),
            KeyCode::Right => v.viewer.scroll_cols(if none { 1 } else { 20 }),
            KeyCode::Char('f' | 'F') if crate::keys::plain(&key) => toggle_follow(v),
            _ => {}
        }
    }
}

fn toggle_follow(v: &mut ViewerScreen) {
    let on = !v.viewer.follow();
    let result = v.viewer.set_follow(on);
    v.report(result);
}
