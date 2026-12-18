//! The application state machine.
//!
//! [`App::handle_event`] consumes an [`AppEvent`] and returns the
//! [`Effect`]s the runtime must perform; everything else (panels, dialogs,
//! the viewer, job bookkeeping) is plain state that rendering reads. The
//! only background work the app starts itself is through the
//! [`JobManager`] it owns and the find thread.

pub mod dialog;
pub mod jobs;
pub mod undo;

mod actions;
mod archive;
mod archive_forms;
mod bindings;
mod bookmark_menu;
mod configure;
mod dirsizes;
mod docview;
mod drive_menu;
mod editor;
mod find;
mod git;
mod help;
mod imageview;
mod job_events;
mod jump;
mod mouse;
mod nav;
mod options;
mod panel_keys;
pub mod preview;
mod quickview;
pub mod secret;
mod sftp;
mod sftp_ops;
mod sftp_prompt;
pub mod tools;
mod tree;
mod viewer;

pub use bookmark_menu::BookmarkMenu;
pub use docview::{DocJob, DocResult};
pub use drive_menu::DriveMenu;
pub use editor::{Cell, EditorScreen, cells, visible_text};
pub use find::FindScreen;
pub use help::help_lines;
pub use imageview::ImageScreen;
pub use jump::JumpBox;
pub use nav::Overlay;
pub use quickview::{PreviewOptions, QuickView, QuickViewContent};
pub use tree::TreeScreen;
pub use viewer::ViewerScreen;

use crate::event::{AppEvent, Effect};
use crate::layout::{list_capacity, main_layout, panel_layout};
use crate::style::Styles;
use crate::theme::ColorMode;
use dialog::{Dialog, Outcome};
use farm_core::associate::AssociationTable;
use farm_core::command_line::{CommandLine, History};
use farm_core::jobs::{ConflictPolicy, JobId, JobManager};
use farm_core::panel::PanelState;
use farm_core::sort::SortMode;
use farm_core::undo::UndoJournal;
use jobs::JobTracker;
use ratatui::layout::Rect;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long entries changed by someone else stay highlighted.
pub const CHANGE_HIGHLIGHT: Duration = Duration::from_secs(5);

/// How long a status message stays up.
pub const MESSAGE_TTL: Duration = Duration::from_secs(6);

const COMMAND_HISTORY_MAX: usize = 500;

/// Which full screen is showing.
pub enum Screen {
    /// The two panels with command line.
    Panels,
    /// F3 viewer.
    Viewer(Box<ViewerScreen>),
    /// F1 key list.
    Help {
        /// First visible line.
        scroll: usize,
    },
    /// F12 jobs list.
    Jobs {
        /// Highlighted running job.
        cursor: usize,
    },
    /// Alt+F7 results.
    Find(Box<FindScreen>),
    /// F4 built-in editor.
    Editor(Box<EditorScreen>),
    /// F3 on an image.
    Image(Box<ImageScreen>),
}

/// A line in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    /// The text.
    pub text: String,
    /// Shown as an error.
    pub error: bool,
    /// When it was posted.
    pub at: Instant,
}

/// Startup parameters of an [`App`].
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Left panel directory.
    pub left: PathBuf,
    /// Right panel directory.
    pub right: PathBuf,
    /// Index into [`THEME_NAMES`](crate::theme::THEME_NAMES).
    pub theme: usize,
    /// Terminal colour support.
    pub color: ColorMode,
    /// Home directory for `cd ~`.
    pub home: Option<PathBuf>,
    /// Initial terminal size `(width, height)`.
    pub size: (u16, u16),
}

/// The whole application state.
pub struct App {
    panels: [PanelState; 2],
    active: usize,
    command: CommandLine,
    history: History,
    nav: nav::NavState,
    screen: Screen,
    dialog: Option<Dialog>,
    prompts: VecDeque<Dialog>,
    tool: Option<tools::Tool>,
    jobs: JobManager,
    tracker: JobTracker,
    undo: UndoJournal,
    /// Running undo jobs: label and step count of the batch each reverses.
    undoing: HashMap<JobId, (String, usize)>,
    sizes: dirsizes::DirSizes,
    git: git::GitPanels,
    styles: Styles,
    color: ColorMode,
    associations: AssociationTable,
    home: Option<PathBuf>,
    size: (u16, u16),
    now: Instant,
    message: Option<StatusMessage>,
    hide_inactive: bool,
    fullscreen: bool,
    quick_view: Option<QuickView>,
    /// Text copied in the editor.
    clipboard: String,
    /// Document text being extracted for F3.
    doc_job: Option<DocJob>,
    /// The image picker, chosen the first time an image is shown.
    picker: Option<Option<ratatui_image::picker::Picker>>,
    /// Extracted document texts.
    doc_cache: farm_core::docs::DocCache,
    quick_search: Option<String>,
    default_policy: ConflictPolicy,
    serial: bool,
    last_click: Option<mouse::Click>,
    settings: configure::ConfigState,
    archives: archive::Archives,
    sftp: sftp::SftpState,
    dirty: bool,
}

impl App {
    /// Opens both panels. Fails if either directory cannot be read.
    pub fn new(config: AppConfig) -> io::Result<App> {
        let left = PanelState::open(&config.left, SortMode::default())?;
        let right = PanelState::open(&config.right, SortMode::default())?;
        let mut nav = nav::NavState::new();
        nav.history.push(right.cwd());
        nav.history.push(left.cwd());
        Ok(App {
            panels: [left, right],
            active: 0,
            command: CommandLine::new(),
            history: History::new(COMMAND_HISTORY_MAX),
            nav,
            screen: Screen::Panels,
            dialog: None,
            prompts: VecDeque::new(),
            tool: None,
            jobs: JobManager::new(),
            tracker: JobTracker::default(),
            undo: UndoJournal::default(),
            undoing: HashMap::new(),
            sizes: dirsizes::DirSizes::default(),
            git: git::GitPanels::default(),
            styles: Styles::new(config.theme, config.color),
            color: config.color,
            associations: AssociationTable::new(),
            home: config.home,
            size: config.size,
            now: Instant::now(),
            message: None,
            hide_inactive: false,
            fullscreen: false,
            quick_view: None,
            clipboard: String::new(),
            doc_job: None,
            picker: None,
            doc_cache: farm_core::docs::DocCache::new(),
            quick_search: None,
            default_policy: ConflictPolicy::Ask,
            serial: true,
            last_click: None,
            settings: configure::ConfigState::default(),
            archives: archive::Archives::default(),
            sftp: sftp::SftpState::default(),
            dirty: true,
        })
    }

    /// Panel `i` (0 = left, 1 = right).
    pub fn panel(&self, i: usize) -> &PanelState {
        &self.panels[i.min(1)]
    }

    /// Mutable access to panel `i`, for rendering's scroll bookkeeping.
    pub fn panel_mut(&mut self, i: usize) -> &mut PanelState {
        &mut self.panels[i.min(1)]
    }

    /// Index of the focused panel.
    pub fn active(&self) -> usize {
        self.active
    }

    /// The focused panel.
    pub fn active_panel(&self) -> &PanelState {
        &self.panels[self.active]
    }

    /// The command line.
    pub fn command_line(&self) -> &CommandLine {
        &self.command
    }

    /// Command history, oldest first.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Visited directories, oldest first.
    pub fn folder_history(&self) -> &[PathBuf] {
        self.nav.history.dirs()
    }

    /// The full screen being shown.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Mutable access to the screen, for rendering.
    pub fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }

    /// The open dialog, if any.
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref()
    }

    /// Job prompts waiting behind the open dialog.
    pub fn queued_prompts(&self) -> usize {
        self.prompts.len()
    }

    /// The background job engine.
    pub fn jobs(&self) -> &JobManager {
        &self.jobs
    }

    /// Display state of running and failed jobs.
    pub fn tracker(&self) -> &JobTracker {
        &self.tracker
    }

    /// Styles of the current theme.
    pub fn styles(&self) -> &Styles {
        &self.styles
    }

    /// Terminal size as last reported.
    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    /// The time of the last tick.
    pub fn now(&self) -> Instant {
        self.now
    }

    /// The terminal's colour mode.
    pub fn color_mode(&self) -> crate::theme::ColorMode {
        self.color
    }

    /// The status message, if still current.
    pub fn message(&self) -> Option<&StatusMessage> {
        self.message.as_ref()
    }

    /// Whether the active panel fills the screen with no bars (Alt+Enter).
    pub fn fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Whether the inactive panel is hidden (Ctrl+P).
    pub fn inactive_hidden(&self) -> bool {
        self.hide_inactive
    }

    /// Quick-view state (Ctrl+Q), when on.
    pub fn quick_view(&self) -> Option<&QuickView> {
        self.quick_view.as_ref()
    }

    /// Mutable quick-view state, for rendering.
    pub fn quick_view_mut(&mut self) -> Option<&mut QuickView> {
        self.quick_view.as_mut()
    }

    /// The quick-search text, while the box is open.
    pub fn quick_search(&self) -> Option<&str> {
        self.quick_search.as_deref()
    }

    /// Conflict policy preselected in copy and move dialogs.
    pub fn default_policy(&self) -> ConflictPolicy {
        self.default_policy
    }

    /// Directories the watcher should observe.
    pub fn watched_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self
            .panels
            .iter()
            .map(|p| p.host_dir().to_path_buf())
            .collect();
        dirs.dedup();
        dirs
    }

    /// Returns whether anything changed since the last call.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Processes one event.
    pub fn handle_event(&mut self, event: AppEvent) -> Vec<Effect> {
        let mut fx = Vec::new();
        match event {
            AppEvent::Key(key) => {
                if key.kind == crossterm::event::KeyEventKind::Release {
                    return fx;
                }
                self.dirty = true;
                self.on_key(key, &mut fx);
            }
            AppEvent::Mouse { event, at } => {
                self.dirty = true;
                self.on_mouse(event, at, &mut fx);
            }
            AppEvent::Paste(text) => {
                self.dirty = true;
                let taken = self.dialog.is_none() && self.nav_paste(&text);
                match self.dialog.as_mut() {
                    Some(d) => d.paste(&text),
                    None if self.tool.is_some() => self.tool_paste(&text),
                    None if matches!(self.screen, Screen::Editor(_)) => self.editor_paste(&text),
                    None if !taken && matches!(self.screen, Screen::Panels) => {
                        self.command.insert_str(&dialog::single_line(&text));
                    }
                    None => {}
                }
            }
            AppEvent::Resize(w, h) => {
                self.size = (w, h);
                self.dirty = true;
            }
            AppEvent::Tick(now) => {
                self.on_tick(now);
                self.poll_tool(&mut fx);
                self.poll_archives(&mut fx);
            }
            AppEvent::Job(ev) => self.on_job_event(ev),
            AppEvent::DirsChanged(dirs) => {
                if let Some(qv) = self.quick_view.as_mut() {
                    qv.invalidate();
                }
                for dir in &dirs {
                    self.invalidate_dir_sizes(dir);
                }
                for i in 0..2 {
                    if dirs.iter().any(|d| d == self.panels[i].host_dir()) {
                        self.refresh_panel(i);
                    }
                }
            }
            AppEvent::Resumed => {
                self.dirty = true;
                self.refresh_panel(0);
                self.refresh_panel(1);
                self.reload_config_if_pending();
                self.tools_resumed();
            }
            AppEvent::EffectFailed(text) => self.error(text),
        }
        self.sync_scroll();
        self.sync_archive_preview();
        fx
    }

    fn on_key(&mut self, key: crossterm::event::KeyEvent, fx: &mut Vec<Effect>) {
        if let Some(dialog) = self.dialog.as_mut() {
            let outcome = dialog.handle_key(key);
            if outcome != Outcome::Pending
                && let Some(dialog) = self.dialog.take()
            {
                self.finish_dialog(dialog, outcome, fx);
                if self.dialog.is_none() {
                    self.dialog = self.prompts.pop_front();
                }
            }
            return;
        }
        if self.tool.is_some() {
            self.tool_key(key);
            return;
        }
        if matches!(self.screen, Screen::Panels) && self.nav_key(key) {
            return;
        }
        match self.screen {
            Screen::Panels => self.panel_key(key, fx),
            Screen::Viewer(_) => self.viewer_key(key),
            Screen::Help { .. } => self.help_key(key),
            Screen::Jobs { .. } => self.jobs_key(key),
            Screen::Find(_) => self.find_key(key),
            Screen::Editor(_) => self.editor_key(key),
            Screen::Image(_) => self.image_key(key),
        }
    }

    fn on_tick(&mut self, now: Instant) {
        self.now = now;
        self.poll_dir_sizes();
        for panel in &mut self.panels {
            let before = panel.recently_changed().len();
            panel.prune_recently_changed(now, CHANGE_HIGHLIGHT);
            self.dirty |= panel.recently_changed().len() != before;
        }
        if self
            .message
            .as_ref()
            .is_some_and(|m| now.saturating_duration_since(m.at) >= MESSAGE_TTL)
        {
            self.message = None;
            self.dirty = true;
        }
        match &mut self.screen {
            Screen::Viewer(v) => self.dirty |= v.tick(now),
            Screen::Find(f) => self.dirty |= f.poll(),
            Screen::Image(i) => self.dirty |= i.preview.poll(),
            _ => {}
        }
        self.nav_tick(now);
        self.poll_quick_view();
        self.poll_document();
        self.poll_git();
    }

    fn post(&mut self, text: String, error: bool) {
        self.message = Some(StatusMessage {
            text,
            error,
            at: self.now.max(Instant::now()),
        });
        self.dirty = true;
    }

    fn info(&mut self, text: impl Into<String>) {
        self.post(text.into(), false);
    }

    fn error(&mut self, text: impl Into<String>) {
        self.post(text.into(), true);
    }

    fn refresh_panel(&mut self, i: usize) {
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
    fn change_dir(&mut self, i: usize, target: &Path) -> bool {
        if let Some(changed) = self.sftp_change_dir(i, target) {
            return changed;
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

    fn after_dir_change(&mut self, i: usize) {
        self.quick_search = None;
        self.record_visit(i);
    }

    fn area(&self) -> Rect {
        Rect::new(0, 0, self.size.0, self.size.1)
    }

    /// The file-list rectangle of panel `i`, if it is shown as a listing.
    pub(crate) fn list_rect(&self, i: usize) -> Option<Rect> {
        let layout = main_layout(
            self.area(),
            self.active,
            self.hide_inactive,
            self.fullscreen,
        );
        layout.panels[i].map(|r| panel_layout(r).list)
    }

    /// How many entries panel `i` shows at once (at least 1).
    pub(crate) fn capacity(&self, i: usize) -> usize {
        let rect = self.list_rect(i).unwrap_or_default();
        list_capacity(rect, self.panels[i].view_mode).max(1)
    }

    /// Keeps both cursors inside their panel's visible window.
    pub fn sync_scroll(&mut self) {
        for i in 0..2 {
            let cap = self.capacity(i);
            self.panels[i].ensure_visible(cap);
        }
    }
}
