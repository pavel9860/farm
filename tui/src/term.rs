//! Terminal setup and teardown.
//!
//! [`Tui`] puts the terminal in raw mode on the alternate screen with mouse
//! capture and bracketed paste; [`Tui::enable_key_disambiguation`] adds
//! unambiguous key reporting where the terminal supports it. The terminal
//! is restored when the guard is dropped and by a panic hook, so a crash
//! never leaves the shell unusable.

use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    supports_keyboard_enhancement,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io::{self, Stdout, Write};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether keyboard enhancement flags are pushed and must be popped.
static ENHANCED_KEYS: AtomicBool = AtomicBool::new(false);
/// Whether the terminal is currently in the TUI state.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK: Once = Once::new();

/// The ratatui terminal type used by the runtime.
pub type Backend = CrosstermBackend<Stdout>;

/// Owns the terminal while the UI runs.
pub struct Tui {
    terminal: Terminal<Backend>,
}

impl Tui {
    /// Enters the TUI state and installs the panic hook.
    pub fn enter() -> io::Result<Tui> {
        install_panic_hook();
        setup(false)?;
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        Ok(Tui { terminal })
    }

    /// Turns on the kitty keyboard protocol's unambiguous key reporting if
    /// `probe` allows it and the terminal supports it.
    ///
    /// [`KeyboardProbe::Query`] asks the terminal and waits up to two
    /// seconds for a terminal that never answers, so call this after the
    /// first frame is on screen. Keys typed meanwhile are kept.
    pub fn enable_key_disambiguation(&mut self, probe: KeyboardProbe) -> io::Result<()> {
        let supported = match probe {
            KeyboardProbe::Skip => false,
            KeyboardProbe::Assume => true,
            KeyboardProbe::Query => supports_keyboard_enhancement().unwrap_or(false),
        };
        if supported && !ENHANCED_KEYS.load(Ordering::Relaxed) {
            push_key_flags(&mut io::stdout())?;
        }
        Ok(())
    }

    /// The ratatui terminal.
    pub fn terminal(&mut self) -> &mut Terminal<Backend> {
        &mut self.terminal
    }

    /// Gives the terminal back to the shell (normal screen, cooked mode),
    /// for running an external program.
    pub fn suspend(&mut self) -> io::Result<()> {
        restore();
        Ok(())
    }

    /// Takes the terminal back after [`suspend`](Self::suspend) and forces
    /// a full redraw.
    pub fn resume(&mut self) -> io::Result<()> {
        setup(ENHANCED_KEYS.load(Ordering::Relaxed))?;
        self.terminal.clear()
    }

    /// Shows the normal screen (previous command output) without leaving
    /// raw mode; [`resume`](Self::resume) returns to the UI.
    pub fn show_user_screen(&mut self) -> io::Result<()> {
        restore();
        enable_raw_mode()?;
        ACTIVE.store(true, Ordering::Relaxed);
        Ok(())
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        restore();
    }
}

fn setup(enhance: bool) -> io::Result<()> {
    enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(
        out,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    if enhance {
        // Best effort: without it the fallback keys still work.
        let _ = push_key_flags(&mut out);
    }
    ACTIVE.store(true, Ordering::Relaxed);
    Ok(())
}

fn push_key_flags(out: &mut Stdout) -> io::Result<()> {
    let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
    execute!(out, PushKeyboardEnhancementFlags(flags))?;
    ENHANCED_KEYS.store(true, Ordering::Relaxed);
    Ok(())
}

/// How [`Tui::enable_key_disambiguation`] decides about the kitty keyboard
/// protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardProbe {
    /// Leave it off without asking.
    Skip,
    /// Turn it on without asking: the terminal is known to support it.
    Assume,
    /// Ask the terminal.
    Query,
}

/// Picks the [`KeyboardProbe`] from the environment, read through `var`.
///
/// `FARM_NO_KBD_PROTOCOL` set to anything but empty or `0` skips the
/// protocol, as does a `TERM` that is unset, `dumb`, `unknown` or `linux`
/// (the console, which reads the protocol's sequences as cursor restores).
/// Terminals that set a `TERM` of their own and implement the protocol are
/// assumed to support it; the request is ignored by versions that do not.
/// Everything else is asked.
pub fn keyboard_probe(var: impl Fn(&str) -> Option<String>) -> KeyboardProbe {
    if var("FARM_NO_KBD_PROTOCOL").is_some_and(|v| !v.is_empty() && v != "0") {
        return KeyboardProbe::Skip;
    }
    let term = var("TERM").unwrap_or_default();
    match term.as_str() {
        "" | "dumb" | "unknown" | "linux" => KeyboardProbe::Skip,
        "xterm-kitty" | "xterm-ghostty" | "foot" | "foot-extra" | "alacritty" => {
            KeyboardProbe::Assume
        }
        _ => KeyboardProbe::Query,
    }
}

/// Best-effort return to the shell's terminal state. Safe to call more
/// than once and from the panic hook.
fn restore() {
    if !ACTIVE.swap(false, Ordering::Relaxed) {
        return;
    }
    let mut out = io::stdout();
    if ENHANCED_KEYS.load(Ordering::Relaxed) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(
        out,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
    let _ = out.flush();
}

fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(vars: &[(&str, &str)]) -> KeyboardProbe {
        keyboard_probe(|k| {
            vars.iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    #[test]
    fn opt_out_and_unknown_terminals_skip_the_query() {
        assert_eq!(probe(&[]), KeyboardProbe::Skip);
        assert_eq!(probe(&[("TERM", "dumb")]), KeyboardProbe::Skip);
        assert_eq!(probe(&[("TERM", "linux")]), KeyboardProbe::Skip);
        let opted_out = [("TERM", "xterm-kitty"), ("FARM_NO_KBD_PROTOCOL", "1")];
        assert_eq!(probe(&opted_out), KeyboardProbe::Skip);
    }

    #[test]
    fn known_terminals_are_assumed_and_others_asked() {
        assert_eq!(probe(&[("TERM", "xterm-kitty")]), KeyboardProbe::Assume);
        assert_eq!(probe(&[("TERM", "foot")]), KeyboardProbe::Assume);
        assert_eq!(probe(&[("TERM", "xterm-256color")]), KeyboardProbe::Query);
        let opt_in = [("TERM", "tmux-256color"), ("FARM_NO_KBD_PROTOCOL", "0")];
        assert_eq!(probe(&opt_in), KeyboardProbe::Query);
    }
}
