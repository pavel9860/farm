//! Helpers shared by the integration tests: building an app over temp
//! directories, sending keys, pumping job events and rendering.

#![allow(dead_code)]

use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, AppConfig};
use farm_tui::event::{AppEvent, Effect};
use farm_tui::theme::{ColorCapability, ColorMode};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

pub const W: u16 = 100;
pub const H: u16 = 30;

/// An app over `left` and `right` at `W`x`H` in truecolor.
pub fn app(left: &Path, right: &Path) -> App {
    app_sized(left, right, (W, H))
}

/// An app at a given size.
pub fn app_sized(left: &Path, right: &Path, size: (u16, u16)) -> App {
    App::new(AppConfig {
        left: left.to_path_buf(),
        right: right.to_path_buf(),
        theme: 0,
        color: ColorMode::Color(ColorCapability::Truecolor),
        home: None,
        size,
    })
    .expect("open panels")
}

/// Creates files (`name`) and directories (`name/`) under `dir`.
pub fn populate(dir: &Path, names: &[&str]) {
    for name in names {
        if let Some(d) = name.strip_suffix('/') {
            fs::create_dir_all(dir.join(d)).unwrap();
        } else {
            fs::write(dir.join(name), name.as_bytes()).unwrap();
        }
    }
}

pub fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) -> Vec<Effect> {
    app.handle_event(AppEvent::key(code, mods))
}

pub fn key(app: &mut App, code: KeyCode) -> Vec<Effect> {
    press(app, code, KeyModifiers::NONE)
}

pub fn ctrl(app: &mut App, c: char) -> Vec<Effect> {
    press(app, KeyCode::Char(c), KeyModifiers::CONTROL)
}

pub fn alt(app: &mut App, c: char) -> Vec<Effect> {
    press(app, KeyCode::Char(c), KeyModifiers::ALT)
}

pub fn fkey(app: &mut App, n: u8, mods: KeyModifiers) -> Vec<Effect> {
    press(app, KeyCode::F(n), mods)
}

/// Types `text` character by character.
pub fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// Name of the active panel's cursor entry.
pub fn cursor_name(app: &App) -> String {
    app.active_panel()
        .cursor_entry()
        .map(|e| e.name.clone())
        .unwrap_or_default()
}

/// Moves the cursor of the active panel onto `name`.
pub fn goto(app: &mut App, name: &str) {
    settle(app);
    for _ in 0..app.active_panel().len() {
        if cursor_name(app) == name {
            return;
        }
        key(app, KeyCode::Down);
    }
    key(app, KeyCode::Home);
    for _ in 0..app.active_panel().len() {
        if cursor_name(app) == name {
            return;
        }
        key(app, KeyCode::Down);
    }
    panic!("no entry named {name}");
}

/// Feeds job events to the app until `done` holds or `timeout` passes.
pub fn pump_until(app: &mut App, timeout: Duration, done: impl Fn(&App) -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if done(app) {
            return true;
        }
        if let Some(ev) = app.jobs().wait_event(Duration::from_millis(20)) {
            app.handle_event(AppEvent::Job(ev));
        }
        app.handle_event(AppEvent::Tick(Instant::now()));
    }
    done(app)
}

/// Pumps ticks until no folder read or quick-view work is pending.
pub fn settle(app: &mut App) {
    assert!(
        pump_until(app, Duration::from_secs(10), |a| !a.reading()),
        "background reads never finished"
    );
}

/// Renders the app into a `w`x`h` test buffer.
pub fn render(app: &mut App, w: u16, h: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    app.handle_event(AppEvent::Resize(w, h));
    terminal.draw(|f| farm_tui::ui::render(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// The buffer's rows as strings (wide characters appear once).
pub fn lines(buf: &Buffer) -> Vec<String> {
    let area = buf.area;
    (area.top()..area.bottom())
        .map(|y| {
            let mut s = String::new();
            let mut x = area.left();
            while x < area.right() {
                let symbol = buf[(x, y)].symbol();
                s.push_str(symbol);
                x += unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16;
            }
            s
        })
        .collect()
}

/// Whether any row contains `needle`.
pub fn contains(buf: &Buffer, needle: &str) -> bool {
    lines(buf).iter().any(|l| l.contains(needle))
}

/// Prints the buffer (for debugging failing tests).
pub fn dump(buf: &Buffer) -> String {
    lines(buf).join("\n")
}
