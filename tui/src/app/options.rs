//! F9 options menu, the history menus, and the help and jobs screens.

use super::dialog::{Control, Dialog, Form, FormKind, Menu, MenuKind, POLICIES};
use super::{App, Screen};
use crate::event::Effect;
use crate::keymap::Action;
use crate::style::Styles;
use crate::theme::THEME_NAMES;
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::sort::SortKey;
use farm_core::view::ViewMode;

/// Entries of the options menu, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionItem {
    Sort(SortKey, &'static str, Action),
    View(ViewMode, &'static str, Action),
    Hidden,
    Filter,
    Theme,
    Queue,
    Policy,
    EditConfig,
    Commands,
}

const OPTION_ITEMS: [OptionItem; 16] = [
    OptionItem::Sort(SortKey::Name, "Sort by name", Action::SortName),
    OptionItem::Sort(
        SortKey::Extension,
        "Sort by extension",
        Action::SortExtension,
    ),
    OptionItem::Sort(
        SortKey::Modified,
        "Sort by modification time",
        Action::SortModified,
    ),
    OptionItem::Sort(SortKey::Size, "Sort by size", Action::SortSize),
    OptionItem::Sort(SortKey::Unsorted, "Unsorted", Action::Unsorted),
    OptionItem::View(ViewMode::Brief, "Brief view", Action::ViewBrief),
    OptionItem::View(ViewMode::Full, "Full view", Action::ViewFull),
    OptionItem::View(ViewMode::Wide, "Wide view", Action::ViewWide),
    OptionItem::View(ViewMode::Detailed, "Detailed view", Action::ViewDetailed),
    OptionItem::Hidden,
    OptionItem::Filter,
    OptionItem::Theme,
    OptionItem::Queue,
    OptionItem::Policy,
    OptionItem::Commands,
    OptionItem::EditConfig,
];

fn mark(on: bool) -> &'static str {
    if on { "• " } else { "  " }
}

impl App {
    fn option_items(&self) -> Vec<(String, String)> {
        let panel = self.active_panel();
        let keys = self.keymap();
        OPTION_ITEMS
            .iter()
            .map(|item| match *item {
                OptionItem::Sort(key, label, action) => {
                    let on = panel.sort().key == key;
                    let dir = if on && panel.sort().reverse {
                        " (reversed)"
                    } else {
                        ""
                    };
                    (format!("{}{label}{dir}", mark(on)), keys.label(action))
                }
                OptionItem::View(mode, label, action) => (
                    format!("{}{label}", mark(panel.view_mode == mode)),
                    keys.label(action),
                ),
                OptionItem::Hidden => (
                    format!("{}Show hidden files", mark(panel.show_hidden())),
                    keys.label(Action::ToggleHidden),
                ),
                OptionItem::Filter => {
                    let current = panel.filter().map_or("none", |m| m.as_str());
                    (format!("  Filter: {current}"), String::new())
                }
                OptionItem::Theme => (
                    format!("  Theme: {}", self.styles.theme_name()),
                    String::new(),
                ),
                OptionItem::Queue => {
                    let mode = if self.serial {
                        "one at a time"
                    } else {
                        "in parallel"
                    };
                    (format!("  Copy queue: {mode}"), String::new())
                }
                OptionItem::Policy => {
                    let name = POLICIES
                        .iter()
                        .find(|(p, _)| *p == self.default_policy)
                        .map_or("Ask", |(_, n)| n);
                    (format!("  Existing files: {name}"), String::new())
                }
                OptionItem::EditConfig => ("  Edit config".into(), String::new()),
                OptionItem::Commands => ("  Commands…".into(), String::new()),
            })
            .collect()
    }

    pub(super) fn options_menu(&mut self) {
        self.dialog = Some(Dialog::Menu(Menu {
            kind: MenuKind::Options,
            title: "Options".into(),
            items: self.option_items(),
            cursor: 0,
        }));
    }

    /// Carries out option `index`; toggles keep the menu open.
    pub(super) fn apply_option(&mut self, mut menu: Menu, index: usize, fx: &mut Vec<Effect>) {
        let Some(item) = OPTION_ITEMS.get(index).copied() else {
            return;
        };
        let a = self.active;
        let keep_open = match item {
            OptionItem::Sort(key, ..) => {
                let mut mode = self.panels[a].sort();
                mode.reverse = mode.key == key && !mode.reverse;
                mode.key = key;
                self.panels[a].set_sort(mode);
                false
            }
            OptionItem::View(mode, ..) => {
                self.panels[a].view_mode = mode;
                false
            }
            OptionItem::Hidden => {
                let show = !self.panels[a].show_hidden();
                self.panels[a].set_show_hidden(show);
                true
            }
            OptionItem::Filter => {
                let current = self.panels[a]
                    .filter()
                    .map_or("", |m| m.as_str())
                    .to_owned();
                self.dialog = Some(Dialog::Form(Form::new(
                    FormKind::Filter,
                    "Filter",
                    vec![
                        Control::text("Show files matching (empty: all):", &current),
                        Control::Label("Directories are always shown.".into()),
                    ],
                )));
                false
            }
            OptionItem::Theme => {
                let next = (self.styles.theme_index() + 1) % THEME_NAMES.len();
                self.styles = Styles::new(next, self.color);
                true
            }
            OptionItem::Queue => {
                self.serial = !self.serial;
                self.jobs.set_serial(self.serial);
                true
            }
            OptionItem::Policy => {
                let at = POLICIES
                    .iter()
                    .position(|(p, _)| *p == self.default_policy)
                    .unwrap_or(0);
                self.default_policy = POLICIES[(at + 1) % POLICIES.len()].0;
                true
            }
            OptionItem::EditConfig => {
                self.edit_config(fx);
                false
            }
            OptionItem::Commands => {
                self.commands_menu();
                false
            }
        };
        if keep_open {
            menu.items = self.option_items();
            self.dialog = Some(Dialog::Menu(menu));
        }
    }

    pub(super) fn folder_history_menu(&mut self) {
        let dirs: Vec<_> = self.folder_history().iter().rev().cloned().collect();
        let items = dirs
            .iter()
            .map(|d| (d.display().to_string(), String::new()))
            .collect();
        self.dialog = Some(Dialog::Menu(Menu {
            kind: MenuKind::FolderHistory(dirs),
            title: "Folder history".into(),
            items,
            cursor: 0,
        }));
    }

    pub(super) fn command_history_menu(&mut self) {
        let lines: Vec<String> = self.history.iter().rev().map(str::to_owned).collect();
        let items = lines.iter().map(|l| (l.clone(), String::new())).collect();
        self.dialog = Some(Dialog::Menu(Menu {
            kind: MenuKind::CommandHistory(lines),
            title: "Command history".into(),
            items,
            cursor: 0,
        }));
    }

    pub(super) fn help_key(&mut self, key: KeyEvent) {
        let page = usize::from(self.size.1.saturating_sub(2)).max(1);
        let max = self.help_lines().len().saturating_sub(page);
        let Screen::Help { scroll } = &mut self.screen else {
            return;
        };
        match key.code {
            KeyCode::Esc | KeyCode::F(1) | KeyCode::F(10) | KeyCode::Enter => {
                self.screen = Screen::Panels;
            }
            KeyCode::Up => *scroll = scroll.saturating_sub(1),
            KeyCode::Down => *scroll = (*scroll + 1).min(max),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
            KeyCode::PageDown => *scroll = (*scroll + page).min(max),
            KeyCode::Home => *scroll = 0,
            KeyCode::End => *scroll = max,
            _ => {}
        }
    }

    pub(super) fn jobs_key(&mut self, key: KeyEvent) {
        let ids: Vec<_> = self.tracker.active().map(|(id, _)| id).collect();
        let Screen::Jobs { cursor } = &mut self.screen else {
            return;
        };
        *cursor = (*cursor).min(ids.len().saturating_sub(1));
        match key.code {
            KeyCode::Esc | KeyCode::F(12) | KeyCode::F(10) => self.screen = Screen::Panels,
            KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::Down => *cursor = (*cursor + 1).min(ids.len().saturating_sub(1)),
            KeyCode::Delete => {
                if let Some(id) = ids.get(*cursor) {
                    self.jobs.cancel(*id);
                }
            }
            _ => {}
        }
    }
}
