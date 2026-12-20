//! The event loop: reads terminal input, drives the [`App`], feeds it job
//! and watcher events, redraws when needed and performs [`Effect`]s.

use crate::app::App;
use crate::event::{AppEvent, Effect};
use crate::shell;
use crate::term::{self, Tui};
use crate::ui;
use crossterm::event::{self, Event, KeyEventKind, MouseEventKind};
use farm_core::watch::DirWatcher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long to wait for input before ticking.
const POLL: Duration = Duration::from_millis(50);

/// Minimum interval between refreshes of one watched directory.
const DEBOUNCE: Duration = Duration::from_millis(100);

/// Converts a terminal event into an app event.
pub fn convert(event: Event, at: Instant) -> Option<AppEvent> {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => Some(AppEvent::Key(key)),
        Event::Mouse(mouse) if mouse.kind != MouseEventKind::Moved => {
            Some(AppEvent::Mouse { event: mouse, at })
        }
        Event::Paste(text) => Some(AppEvent::Paste(text)),
        Event::Resize(w, h) => Some(AppEvent::Resize(w, h)),
        _ => None,
    }
}

/// Runs the UI until the user quits; returns the active panel's directory.
pub fn run(mut app: App) -> io::Result<PathBuf> {
    let mut tui = Tui::enter()?;
    crate::graphics::probe();
    let size = tui.terminal().size()?;
    app.handle_event(AppEvent::Resize(size.width, size.height));
    let mut watcher = DirWatcher::new();
    let mut watched: Vec<PathBuf> = Vec::new();
    let mut probe = Some(term::keyboard_probe(|k| std::env::var(k).ok()));
    loop {
        let dirs = app.watched_dirs();
        if dirs != watched {
            watcher.set_dirs(&dirs);
            watched = dirs;
        }
        if app.take_dirty() {
            tui.terminal().draw(|frame| ui::render(frame, &mut app))?;
        }
        if let Some(probe) = probe.take() {
            tui.enable_key_disambiguation(probe)?;
        }
        let mut effects = Vec::new();
        if event::poll(POLL)? {
            loop {
                if let Some(ev) = convert(event::read()?, Instant::now()) {
                    effects.extend(app.handle_event(ev));
                }
                if !effects.is_empty() || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        for job_event in app.jobs().try_events() {
            effects.extend(app.handle_event(AppEvent::Job(job_event)));
        }
        let now = Instant::now();
        let changed = watcher.drain_debounced(now, DEBOUNCE);
        if !changed.is_empty() {
            effects.extend(app.handle_event(AppEvent::DirsChanged(changed)));
        }
        effects.extend(app.handle_event(AppEvent::Tick(now)));
        for effect in effects {
            if let Some(cwd) = perform(&mut tui, &mut app, effect)? {
                return Ok(cwd);
            }
        }
    }
}

/// Carries out one effect. Returns the final directory on quit.
fn perform(tui: &mut Tui, app: &mut App, effect: Effect) -> io::Result<Option<PathBuf>> {
    match effect {
        Effect::Quit { cwd } => return Ok(Some(cwd)),
        Effect::Renamed { .. } => {}
        Effect::RunShell { cmd, cwd } => {
            let result = suspended(tui, || {
                println!("{}$ {cmd}", cwd.display());
                shell::run_foreground(shell::shell_command(&cmd, &cwd)).map(drop)
            })?;
            after_external(
                tui,
                app,
                result.map_err(|e| format!("Cannot run the shell: {e}")),
            )?;
        }
        Effect::Edit { path, cwd } => {
            let editor = shell::editor(|k| std::env::var_os(k));
            let result = suspended(tui, || {
                shell::run_foreground(shell::editor_command(&editor, &path, &cwd)).map(drop)
            })?;
            let result =
                result.map_err(|e| format!("Cannot start {}: {e}", editor.to_string_lossy()));
            after_external(tui, app, result)?;
        }
        Effect::OpenSystem { path } => {
            if let Err(err) = shell::open_with_system(&path) {
                app.handle_event(AppEvent::EffectFailed(open_error(&path, &err)));
            }
        }
        Effect::ShowUserScreen => {
            tui.show_user_screen()?;
            loop {
                if let Event::Key(key) = event::read()?
                    && key.kind == KeyEventKind::Press
                {
                    break;
                }
            }
            tui.resume()?;
            let size = tui.terminal().size()?;
            app.handle_event(AppEvent::Resize(size.width, size.height));
        }
    }
    Ok(None)
}

fn open_error(path: &Path, err: &io::Error) -> String {
    format!("Cannot open {}: {err}", path.display())
}

/// Runs `f` with the terminal given back to the shell.
fn suspended<T>(tui: &mut Tui, f: impl FnOnce() -> io::Result<T>) -> io::Result<io::Result<T>> {
    tui.suspend()?;
    let result = f();
    let _ = io::stdout().flush();
    tui.resume()?;
    Ok(result)
}

fn after_external(tui: &mut Tui, app: &mut App, result: Result<(), String>) -> io::Result<()> {
    let size = tui.terminal().size()?;
    app.handle_event(AppEvent::Resize(size.width, size.height));
    app.handle_event(AppEvent::Resumed);
    if let Err(message) = result {
        app.handle_event(AppEvent::EffectFailed(message));
    }
    Ok(())
}
