//! Inputs to the [`App`](crate::app::App) state machine and the side
//! effects it asks the runtime to carry out.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use farm_core::jobs::JobEvent;
use std::path::PathBuf;
use std::time::Instant;

/// Something that happened, fed to [`App::handle_event`](crate::app::App::handle_event).
#[derive(Debug, Clone)]
pub enum AppEvent {
    /// A key press.
    Key(KeyEvent),
    /// A mouse action; `at` is when it happened, for double-click detection.
    Mouse {
        /// The crossterm mouse event.
        event: MouseEvent,
        /// When it arrived.
        at: Instant,
    },
    /// Bracketed paste.
    Paste(String),
    /// The terminal was resized to `(width, height)`.
    Resize(u16, u16),
    /// Periodic tick from the event loop.
    Tick(Instant),
    /// An event from the background job engine.
    Job(JobEvent),
    /// The watcher saw changes in these directories.
    DirsChanged(Vec<PathBuf>),
    /// The terminal was given back after an external program ran.
    Resumed,
    /// The runtime could not carry out an effect.
    EffectFailed(String),
}

impl AppEvent {
    /// A key press event with the given code and modifiers.
    pub fn key(code: KeyCode, modifiers: KeyModifiers) -> AppEvent {
        AppEvent::Key(KeyEvent::new_with_kind(
            code,
            modifiers,
            KeyEventKind::Press,
        ))
    }
}

/// A side effect for the runtime to perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Suspend the UI and run `cmd` through the shell in `cwd`.
    RunShell {
        /// The command line.
        cmd: String,
        /// Working directory.
        cwd: PathBuf,
    },
    /// Suspend the UI and open `path` in the user's editor.
    Edit {
        /// File to edit.
        path: PathBuf,
        /// Working directory for the editor.
        cwd: PathBuf,
    },
    /// Hand `path` to the desktop's default application, without suspending.
    OpenSystem {
        /// File to open.
        path: PathBuf,
    },
    /// Show the terminal's normal screen until a key is pressed.
    ShowUserScreen,
    /// A batch rename finished: the `(from, to)` pairs performed, for an
    /// undo journal to record (renaming them reversed undoes the batch).
    Renamed {
        /// Old and new paths.
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    /// Exit, reporting `cwd` as the directory to change to.
    Quit {
        /// The active panel's directory.
        cwd: PathBuf,
    },
}
