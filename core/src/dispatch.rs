//! Command-line dispatch: decides whether a submitted line is handled
//! internally (`cd`) or run by the shell.

use std::path::{Path, PathBuf};

/// What a submitted command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Blank input (or a bare `cd` with no home directory known).
    Empty,
    /// Change the active panel's directory. The path is absolute when
    /// `cwd` is, but not normalized.
    ChangeDir(PathBuf),
    /// `cd -`: return to the previous directory.
    ChangeDirBack,
    /// Anything else, trimmed, to be run by the shell.
    Shell(String),
}

/// Parses one command line typed in a panel whose directory is `cwd`.
///
/// `cd` with no argument goes to `home`; `cd -` goes back; `~` and `~/x`
/// expand to `home` (kept literal when `home` is `None`); relative paths
/// are joined to `cwd`. One level of matching single or double quotes
/// around the argument is removed, and a quoted argument is taken
/// literally (`cd "-"` enters a directory named `-`). Everything else
/// non-blank is a shell command. The environment is never consulted.
pub fn parse_command(input: &str, cwd: &Path, home: Option<&Path>) -> Command {
    let line = input.trim();
    if line.is_empty() {
        return Command::Empty;
    }
    let arg = match line.strip_prefix("cd") {
        Some("") => "",
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => return Command::Shell(line.to_owned()),
    };
    let (arg, quoted) = strip_quotes(arg);
    if arg.is_empty() {
        return home.map_or(Command::Empty, |h| Command::ChangeDir(h.to_path_buf()));
    }
    if quoted {
        // As in a shell, a quoted `-` or `~` is a plain name.
        return Command::ChangeDir(cwd.join(arg));
    }
    if arg == "-" {
        return Command::ChangeDirBack;
    }
    if let Some(home) = home {
        if arg == "~" {
            return Command::ChangeDir(home.to_path_buf());
        }
        if let Some(rest) = arg.strip_prefix("~/") {
            return Command::ChangeDir(home.join(rest));
        }
    }
    Command::ChangeDir(cwd.join(arg))
}

/// The argument without one level of matching quotes, and whether it had
/// them.
fn strip_quotes(arg: &str) -> (&str, bool) {
    for quote in ['"', '\''] {
        if let Some(inner) = arg.strip_prefix(quote).and_then(|a| a.strip_suffix(quote)) {
            return (inner, true);
        }
    }
    (arg, false)
}
