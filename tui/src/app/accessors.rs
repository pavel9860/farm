//! Read-only views of [`App`] for the renderer and the tests.

use super::*;

impl App {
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
}
