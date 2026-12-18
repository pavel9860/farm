//! Ctrl+G: the frecency jump box, and `z` / `zi` on the command line.

use super::App;
use super::dialog::edit_line;
use super::nav::{Overlay, epoch_now};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::command_line::CommandLine;
use farm_core::dispatch::{Command, parse_command};
use farm_core::frecency::{Match, ZCommand};
use std::path::PathBuf;

/// Most candidates the box lists.
const MAX_RESULTS: usize = 200;

/// State of the jump box: the query and its ranked matches.
pub struct JumpBox {
    query: CommandLine,
    results: Vec<Match>,
    cursor: usize,
    /// First visible result; maintained by rendering.
    pub scroll: usize,
}

impl JumpBox {
    /// The query being typed.
    pub fn query(&self) -> &CommandLine {
        &self.query
    }

    /// Ranked matches, best first.
    pub fn results(&self) -> &[Match] {
        &self.results
    }

    /// Highlighted match.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Inserts pasted text into the query.
    pub(super) fn paste(&mut self, text: &str) {
        self.query.insert_str(text);
    }
}

impl App {
    /// Ranked jump candidates for `query`, without the active panel's own
    /// directory.
    fn jump_candidates(&self, query: &str) -> Vec<Match> {
        let here = self.active_panel().cwd();
        let mut matches = self
            .nav
            .frecency
            .query(query, &self.nav.zoxide, epoch_now());
        matches.retain(|m| m.path != here);
        matches.truncate(MAX_RESULTS);
        matches
    }

    /// Opens the jump box with `query` typed in.
    pub(super) fn open_jump_box(&mut self, query: &str) {
        let mut line = CommandLine::new();
        line.set_text(query);
        let results = self.jump_candidates(query);
        self.nav.overlay = Some(Overlay::Jump(JumpBox {
            query: line,
            results,
            cursor: 0,
            scroll: 0,
        }));
    }

    /// Re-ranks the open jump box (the query or the candidates changed).
    pub(super) fn refresh_jump_results(&mut self) {
        let Some(Overlay::Jump(jump)) = &self.nav.overlay else {
            return;
        };
        let results = self.jump_candidates(jump.query.text());
        if let Some(Overlay::Jump(jump)) = self.nav.overlay.as_mut() {
            jump.results = results;
            jump.cursor = 0;
            jump.scroll = 0;
        }
    }

    pub(super) fn jump_key(&mut self, key: KeyEvent) {
        let Some(Overlay::Jump(jump)) = self.nav.overlay.as_mut() else {
            return;
        };
        let last = jump.results.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => self.nav.overlay = None,
            KeyCode::Up => jump.cursor = jump.cursor.saturating_sub(1),
            KeyCode::Down => jump.cursor = (jump.cursor + 1).min(last),
            KeyCode::PageUp => jump.cursor = jump.cursor.saturating_sub(10),
            KeyCode::PageDown => jump.cursor = (jump.cursor + 10).min(last),
            KeyCode::Enter => {
                let target = jump.results.get(jump.cursor).map(|m| m.path.clone());
                if let Some(path) = target {
                    self.nav.overlay = None;
                    self.go_to_dir(&path, "Jump", true);
                }
            }
            _ => {
                let before = jump.query.text().to_owned();
                if edit_line(&mut jump.query, key) && jump.query.text() != before {
                    self.refresh_jump_results();
                }
            }
        }
    }

    /// Runs a `z` / `zi` command line. Returns false if `line` is not one.
    pub(super) fn run_z_command(&mut self, line: &str) -> bool {
        let Some(command) = farm_core::frecency::parse_z(line) else {
            return false;
        };
        let a = self.active;
        match command {
            ZCommand::Interactive(words) => self.open_jump_box(&words),
            ZCommand::Jump(words) => match self.jump_candidates(&words).first() {
                Some(best) => {
                    let path: PathBuf = best.path.clone();
                    self.go_to_dir(&path, "z", true);
                }
                None => self.error(format!("z: no directory matches \"{words}\"")),
            },
            ZCommand::ChangeDir(arg) => {
                let cwd = self.panels[a].cwd().to_path_buf();
                match parse_command(&format!("cd {arg}"), &cwd, self.home.as_deref()) {
                    Command::ChangeDir(path) => {
                        self.change_dir(a, &path);
                    }
                    Command::ChangeDirBack => {
                        if let Some(prev) = self.panels[a].prev_dir().map(PathBuf::from) {
                            self.change_dir(a, &prev);
                        }
                    }
                    Command::Empty | Command::Shell(_) => {}
                }
            }
        }
        true
    }
}
