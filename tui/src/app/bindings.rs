//! Running a keymap [`Action`] on the panels screen.

use super::dialog::{FormKind, TransferOp};
use super::{App, Screen};
use crate::event::Effect;
use crate::keymap::{Action, Keymap};
use farm_core::sort::SortKey;
use farm_core::view::ViewMode;
use std::path::Path;

impl App {
    /// The panels-screen keymap in effect.
    pub fn keymap(&self) -> &Keymap {
        &self.settings.keymap
    }

    /// Carries out `action` on the panels screen.
    pub(super) fn run_action(&mut self, action: Action, fx: &mut Vec<Effect>) {
        let a = self.active;
        if self.sftp_action(action) || self.archive_action(action) {
            return;
        }
        match action {
            Action::Help => self.screen = Screen::Help { scroll: 0 },
            Action::UserMenu => self.user_menu(),
            Action::View => self.view_cursor(fx),
            Action::Edit => self.edit_cursor(fx, true),
            Action::EditExternal => self.edit_cursor(fx, false),
            Action::Copy => self.transfer_dialog(TransferOp::Copy, false),
            Action::CopyHere => self.transfer_dialog(TransferOp::Copy, true),
            Action::Move => self.transfer_dialog(TransferOp::Move, false),
            Action::Rename => self.transfer_dialog(TransferOp::Move, true),
            Action::Mkdir => self.mkdir_dialog(),
            Action::Find => self.find_dialog(),
            Action::Trash => self.confirm_delete(false),
            Action::Delete => self.confirm_delete(true),
            Action::Options => self.options_menu(),
            Action::Quit => self.confirm_quit(),
            Action::Jobs => self.screen = Screen::Jobs { cursor: 0 },
            Action::CommandHistory => self.command_history_menu(),
            Action::FolderHistory => self.folder_history_menu(),
            Action::EditConfig => self.edit_config(fx),
            Action::Commands => self.commands_menu(),
            Action::Refresh => {
                self.refresh_panel_in_background(0);
                self.refresh_panel_in_background(1);
            }
            Action::SwitchPanel => self.active = 1 - a,
            Action::SwapPanels => {
                self.panels.swap(0, 1);
                self.quick_view = None;
            }
            Action::Fullscreen => self.fullscreen = !self.fullscreen,
            Action::ToggleInactive => self.hide_inactive = !self.hide_inactive,
            Action::QuickView => self.toggle_quick_view(),
            Action::UserScreen => fx.push(Effect::ShowUserScreen),
            Action::ToggleHidden => {
                let show = !self.panels[a].show_hidden();
                self.panels[a].set_show_hidden(show);
            }
            Action::ViewBrief => self.panels[a].view_mode = ViewMode::Brief,
            Action::ViewFull => self.panels[a].view_mode = ViewMode::Full,
            Action::ViewWide => self.panels[a].view_mode = ViewMode::Wide,
            Action::ViewDetailed => self.panels[a].view_mode = ViewMode::Detailed,
            Action::SortName => self.sort_by(SortKey::Name),
            Action::SortExtension => self.sort_by(SortKey::Extension),
            Action::SortModified => self.sort_by(SortKey::Modified),
            Action::SortSize => self.sort_by(SortKey::Size),
            Action::Unsorted => self.sort_by(SortKey::Unsorted),
            Action::CursorUp => self.panels[a].move_cursor(-1),
            Action::CursorDown => self.panels[a].move_cursor(1),
            Action::CursorLeft | Action::CursorRight => {
                if self.panels[a].view_mode == ViewMode::Brief {
                    let rows = self.list_rect(a).map_or(1, |r| r.height.max(1) as isize);
                    let delta = if action == Action::CursorLeft {
                        -rows
                    } else {
                        rows
                    };
                    self.panels[a].move_cursor(delta);
                }
            }
            Action::PageUp => {
                let cap = self.capacity(a);
                self.panels[a].page_up(cap);
            }
            Action::PageDown => {
                let cap = self.capacity(a);
                self.panels[a].page_down(cap);
            }
            Action::CursorHome => self.panels[a].cursor_home(),
            Action::CursorEnd => self.panels[a].cursor_end(),
            Action::Open => self.open_cursor(fx),
            Action::EnterDir => {
                if !self.archive_open(true)
                    && self.panels[a].cursor_entry().is_some_and(|e| e.is_dir())
                {
                    self.open_cursor(fx);
                }
            }
            Action::GoParent => self.go_parent(a),
            Action::GoRoot => {
                let root = self.panels[a]
                    .cwd()
                    .ancestors()
                    .last()
                    .map(Path::to_path_buf);
                if let Some(root) = root {
                    self.change_dir(a, &root);
                }
            }
            Action::QuickSearch => self.quick_search = Some(String::new()),
            Action::Select => self.panels[a].toggle_cursor_and_advance(),
            Action::SelectUp => {
                let panel = &mut self.panels[a];
                let at = panel.cursor();
                panel.toggle_cursor_and_advance();
                panel.set_cursor(at);
                panel.move_cursor(-1);
            }
            Action::SelectMask => self.mask_dialog(FormKind::SelectMask),
            Action::DeselectMask => self.mask_dialog(FormKind::DeselectMask),
            Action::InvertSelection => self.panels[a].invert_selection(),
            Action::Cancel => {
                if !self.cancel_nav() && !self.cancel_editor_load() && !self.cancel_dir_sizes() {
                    self.command.clear();
                    self.history.reset_navigation();
                }
            }
            Action::InsertName => self.insert_cursor_name(),
            Action::InsertLeftPath => self.insert_panel_path(0),
            Action::InsertRightPath => self.insert_panel_path(1),
            Action::HistoryPrev => self.history_older(),
            Action::HistoryNext => self.history_newer(),
            Action::DeleteWord => self.command.delete_word_back(),
            Action::Bookmarks => self.open_bookmark_menu(),
            Action::Jump => self.open_jump_box(""),
            Action::Tree => self.open_tree(),
            Action::Undo => self.undo_last(),
            Action::MultiRename
            | Action::EditorRename
            | Action::Attributes
            | Action::Link
            | Action::Compare => self.tool_action(action, fx),
            Action::Checkpoint | Action::Changes | Action::Diff => self.safety_action(action),
            Action::SetBookmark(digit) => self.set_bookmark_key(digit),
            Action::ArchiveAdd => self.pack_dialog(),
            Action::Connect => self.connect_dialog(),
            Action::DriveLeft => self.open_drive_menu(0),
            Action::DriveRight => self.open_drive_menu(1),
        }
    }

    fn sort_by(&mut self, key: SortKey) {
        let panel = &mut self.panels[self.active];
        let mut mode = panel.sort();
        if mode.key == key {
            mode.reverse = !mode.reverse;
        } else {
            mode.key = key;
            mode.reverse = false;
        }
        panel.set_sort(mode);
    }
}
