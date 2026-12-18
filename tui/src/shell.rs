//! Building and running external commands: shell quoting, the user's
//! shell and editor, and the desktop "open" command.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

/// Double-quotes `arg` for `cmd.exe`. `%` is expanded even inside quotes,
/// so each one is written outside them behind a caret (`"a"^%"b"`).
fn quote_cmd(arg: &str) -> String {
    format!("\"{}\"", arg.replace('"', "\"\"").replace('%', "\"^%\""))
}

/// Quotes `arg` for the platform shell if it contains anything but
/// characters that are always safe unquoted.
///
/// On Unix the result reads back as `arg` in POSIX shells and in fish
/// alike: the text goes in single quotes, and each single quote or
/// backslash is written outside them, escaped by a backslash (fish, unlike
/// `sh`, treats a backslash inside single quotes as an escape).
pub fn quote(arg: &str) -> String {
    let safe = |c: char| c.is_alphanumeric() || "._-/+@:,".contains(c);
    if !arg.is_empty() && arg.chars().all(safe) {
        return arg.to_owned();
    }
    if cfg!(windows) {
        return quote_cmd(arg);
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for c in arg.chars() {
        match c {
            '\'' => out.push_str("'\\''"),
            '\\' => out.push_str("'\\\\'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// The editor command: `$VISUAL`, then `$EDITOR`, then `vi` (`notepad` on
/// Windows). Values are looked up with `var`.
pub fn editor(var: impl Fn(&str) -> Option<OsString>) -> OsString {
    ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|name| var(name))
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from(if cfg!(windows) { "notepad" } else { "vi" }))
}

/// A command that runs `line` through the user's shell in `cwd`.
pub fn shell_command(line: &str, cwd: &Path) -> Command {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new(std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd".into()));
        c.arg("/C").arg(line);
        c
    } else {
        let shell = std::env::var_os("SHELL")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into());
        let mut c = Command::new(shell);
        c.arg("-c").arg(line);
        c
    };
    cmd.current_dir(cwd);
    cmd
}

/// A command that opens `path` in `editor`. On Unix the editor value is
/// interpreted by `sh` so it may carry arguments (`code -w`); the path is
/// passed as a separate argument and never re-parsed.
pub fn editor_command(editor: &OsString, path: &Path, cwd: &Path) -> Command {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new(editor);
        c.arg(path);
        c
    } else {
        let mut script = editor.clone();
        script.push(" \"$1\"");
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(script).arg("sh").arg(path);
        c
    };
    cmd.current_dir(cwd);
    cmd
}

/// Runs `cmd` in the foreground with the terminal attached.
pub fn run_foreground(mut cmd: Command) -> io::Result<ExitStatus> {
    cmd.stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
}

/// Starts the desktop's default application for `path` in the background,
/// detached from the terminal.
pub fn open_with_system(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        farm_core::platform::shell_open(path)
    }
    #[cfg(not(windows))]
    open_with_command(path)
}

#[cfg(not(windows))]
fn open_with_command(path: &Path) -> io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    #[test]
    fn cmd_quoting_hides_percent_from_expansion() {
        assert_eq!(super::quote_cmd("a b"), "\"a b\"");
        assert_eq!(super::quote_cmd("50%\"x"), "\"50\"^%\"\"\"x\"");
    }

    use super::*;

    #[test]
    #[cfg(unix)]
    fn quoting_leaves_safe_names_alone() {
        assert_eq!(quote("file-1.txt"), "file-1.txt");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), "'it'\\''s'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$(rm)"), "'$(rm)'");
    }

    #[test]
    fn editor_prefers_visual_then_editor() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        assert_eq!(editor(env(&[("VISUAL", "nano"), ("EDITOR", "ed")])), "nano");
        assert_eq!(editor(env(&[("VISUAL", ""), ("EDITOR", "ed")])), "ed");
        let fallback = if cfg!(windows) { "notepad" } else { "vi" };
        assert_eq!(editor(env(&[])), fallback);
    }
}
