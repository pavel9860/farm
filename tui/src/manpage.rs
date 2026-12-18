//! The `farm(1)` manual page, generated from the option table and the
//! built-in keymap so it cannot drift from them. `doc/farm.1` holds the
//! output; a test fails when it is out of date (rerun it with
//! `FARM_UPDATE_DOCS=1` to rewrite the file).

use crate::app::help_lines;
use crate::cli::{OPTIONS, OptionSpec, OptionValue};
use crate::keymap::Keymap;
use crate::theme::THEME_NAMES;
use std::fmt::Write;

/// Environment variables farm reads, and what they do.
pub const ENVIRONMENT: &[(&str, &str)] = &[
    (
        "FARM_CONFIG",
        "Config file to read instead of the platform location (only this file when set).",
    ),
    (
        "FARM_THEME",
        "Colour theme when --theme is not given; overrides ui.theme in the config.",
    ),
    (
        "FARM_NO_ZOXIDE",
        "When set and not empty, the jump box (Ctrl+G, z) does not import zoxide's database.",
    ),
    (
        "FARM_NO_KBD_PROTOCOL",
        "When set to anything but empty or 0, farm does not enable the kitty keyboard \
         protocol (use it when a terminal or multiplexer misreads the protocol's sequences).",
    ),
    (
        "NO_COLOR",
        "When set and not empty, farm draws without colour (https://no-color.org).",
    ),
    (
        "COLORTERM",
        "truecolor or 24bit selects 24-bit colour; otherwise a TERM containing 256color \
         selects 256 colours, else 16.",
    ),
    (
        "TERM",
        "Colour depth, keyboard protocol and image protocol detection; dumb, unknown and \
         linux get no keyboard protocol.",
    ),
    (
        "TERM_PROGRAM, KITTY_WINDOW_ID, WEZTERM_EXECUTABLE, LC_TERMINAL, KONSOLE_VERSION",
        "Which image protocol quick view uses with [preview] images = \"auto\".",
    ),
    (
        "TMUX",
        "Inside tmux (or a TERM of screen* or tmux*) images fall back to half blocks.",
    ),
    (
        "VISUAL, EDITOR",
        "Editor for F4, rename in $EDITOR and F9 > Edit config (VISUAL first).",
    ),
    (
        "SHELL",
        "Shell that runs the command line, the user menu and association commands \
         (COMSPEC, normally cmd.exe, on Windows).",
    ),
    (
        "HOME, XDG_CONFIG_HOME, XDG_DATA_HOME",
        "Where the config file and the state files are looked for on Linux and macOS.",
    ),
    (
        "APPDATA, LOCALAPPDATA, USERPROFILE",
        "Where the config file and the state files are looked for on Windows.",
    ),
    (
        "PATH",
        "Where git (git status column), zoxide, 7z/7zz/7za and bsdtar (7z and rar \
         archives) and the system opener are found.",
    ),
];

/// Escapes `text` for a roff text line.
fn roff(text: &str) -> String {
    let escaped = text.replace('\\', "\\e").replace('-', "\\-");
    if escaped.starts_with(['.', '\'']) {
        format!("\\&{escaped}")
    } else {
        escaped
    }
}

fn option_usage(o: &OptionSpec) -> String {
    let value = match o.value {
        OptionValue::Flag => "",
        OptionValue::Theme => " \\fINAME\\fR",
        OptionValue::File => " \\fIPATH\\fR",
        OptionValue::Shell => " \\fISHELL\\fR",
    };
    let long = format!("\\fB\\-\\-{}\\fR", o.long.replace('-', "\\-"));
    match o.short {
        Some(c) => format!("\\fB\\-{c}\\fR, {long}{value}"),
        None => format!("{long}{value}"),
    }
}

fn option_text(o: &OptionSpec) -> String {
    match o.long {
        "theme" => format!(
            "Colour theme, one of {}. Overrides FARM_THEME and ui.theme.",
            THEME_NAMES.join(", ")
        ),
        "cwd-file" => "When farm quits, write the active panel's directory to PATH (no trailing \
                       newline), for a shell function that changes to it."
            .into(),
        "check-config" => "Validate the config file and report every problem with its line and \
                           column; exit status 1 if there are errors."
            .into(),
        "print-default-config" => "Print the commented default config file.".into(),
        "completions" => "Print a completion script for SHELL (bash, zsh or fish).".into(),
        "help" => "Show usage and exit.".into(),
        "version" => "Show the version (and the git commit it was built from) and exit.".into(),
        _ => o.help.into(),
    }
}

const HEAD: &str = r#".TH FARM 1 "December 2026" "farm VERSION" "User Commands"
.SH NAME
farm \- keyboard\-first dual\-pane terminal file manager
.SH SYNOPSIS
.B farm
.RI [ LEFT " [" RIGHT ]]
.RB [ \-\-theme
.IR NAME ]
.RB [ \-\-cwd\-file
.IR PATH ]
.br
.B farm
.BR \-\-check\-config " | " \-\-print\-default\-config " | " \-\-completions
.I SHELL
.br
.B farm
.BR \-h " | " \-V
.SH DESCRIPTION
.B farm
is an orthodox (two\-panel) file manager for the terminal in the tradition of
Far Manager and Norton Commander.
Two panels list folders side by side; a command line under them runs shell
commands in the active panel's folder.
Copying, moving, deleting, searching, folder sizes and previews run in the
background and can be cancelled, the panels follow changes on disk, and
deleting moves to the trash by default (Ctrl+Z undoes the last trash, move,
rename or new folder).
Archives (zip, tar, tar.gz/bz2/xz/zst; 7z and rar through an installed 7\-Zip
or bsdtar) open as read\-only folders.
.PP
.I LEFT
and
.I RIGHT
are the folders the panels start in; both default to the current folder, and
.I RIGHT
defaults to
.IR LEFT .
.SH OPTIONS
"#;

const TAIL: &str = r#".SH CONFIGURATION
farm reads one TOML file, the first that exists of:
.TP
any platform
.B $FARM_CONFIG
(only this file when set)
.TP
Linux, BSD
.BR $XDG_CONFIG_HOME/farm/config.toml ", " ~/.config/farm/config.toml
.TP
macOS
.BR $XDG_CONFIG_HOME/farm/config.toml ", " "~/Library/Application Support/farm/config.toml" ", " ~/.config/farm/config.toml
.TP
Windows
.B %APPDATA%\efarm\econfig.toml
.PP
Without a file every setting has its default.
F9 > Edit config opens the file in the editor (creating it from the commented
default) and reloads it when the editor exits.
A broken file never stops farm: problems are listed at startup and by
.BR "farm \-\-check\-config" .
.B farm \-\-print\-default\-config
prints every setting with its default and an explanation, including the
.B [keys]
section that rebinds the keys above and the list of action names.
.SH FILES
.TP
.I config.toml
See CONFIGURATION.
.TP
.IR bookmarks.toml ", " frecency.txt ", " folder_history.txt
Bookmarks, the jump box's frecency database and the folder history, in
.B $XDG_DATA_HOME/farm
(default
.BR ~/.local/share/farm )
on Linux,
.B ~/Library/Application Support/farm
on macOS and
.B %LOCALAPPDATA%\efarm
on Windows.
A file farm cannot read is renamed to
.I NAME.corrupt
rather than overwritten.
.SH EXIT STATUS
.TP
.B 0
Success.
.TP
.B 1
A terminal error while running, or
.B \-\-check\-config
found errors.
.TP
.B 2
Bad arguments, a folder that cannot be opened, or standard input or output
not a terminal.
.SH NOTES
Terminals without the kitty keyboard protocol cannot send some chords
(Ctrl+M arrives as Enter, Ctrl+I as Tab, Ctrl+[ as Esc, Ctrl+Shift+letter as
Ctrl+letter); F1 marks such keys with *, and the F9 menus reach the same
actions.
Some desktops take Alt+F1 and Alt+F2 for themselves; rebind
.B drive_left
and
.B drive_right
in
.B [keys]
if so.
.SH SEE ALSO
.BR git (1),
.BR zoxide (1),
.BR mc (1)
"#;

/// The manual page as roff source.
pub fn man_page() -> String {
    let mut out = HEAD.replace("VERSION", env!("CARGO_PKG_VERSION"));
    for o in OPTIONS {
        let _ = writeln!(out, ".TP\n{}\n{}", option_usage(o), roff(&option_text(o)));
    }
    out.push_str(
        ".SH KEYS\nThe built\\-in keymap of the panels screen; F1 shows the keys in effect.\n",
    );
    for (keys, what) in help_lines(&Keymap::default()) {
        if keys.is_empty() {
            if what.starts_with("Keys marked") {
                let _ = writeln!(out, "{}.", roff(&what));
            } else {
                let _ = writeln!(out, ".SS {}", roff(&what));
            }
        } else {
            let _ = writeln!(out, ".TP\n\\fB{}\\fR\n{}", roff(&keys), roff(&what));
        }
    }
    out.push_str(TAIL.split(".SH FILES").next().unwrap_or(""));
    out.push_str(".SH ENVIRONMENT\n");
    for (name, what) in ENVIRONMENT {
        let _ = writeln!(out, ".TP\n\\fB{}\\fR\n{}", roff(name), roff(what));
    }
    if let Some((_, files)) = TAIL.split_once(".SH FILES") {
        out.push_str(".SH FILES");
        out.push_str(files);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roff_escapes_backslashes_dashes_and_control_lines() {
        assert_eq!(roff("Ctrl+\\"), "Ctrl+\\e");
        assert_eq!(roff("--x"), "\\-\\-x");
        assert_eq!(roff(".hidden"), "\\&.hidden");
        assert_eq!(roff("'q"), "\\&'q");
    }

    #[test]
    fn page_covers_options_keys_and_environment() {
        let page = man_page();
        for o in OPTIONS {
            assert!(page.contains(&o.long.replace('-', "\\-")), "{}", o.long);
        }
        for name in [
            "FARM_THEME",
            "FARM_NO_ZOXIDE",
            "FARM_NO_KBD_PROTOCOL",
            "FARM_CONFIG",
        ] {
            assert!(page.contains(name), "{name}");
        }
        assert!(page.contains(".SS Panels"));
        assert!(page.contains("Alt+F1"));
        assert!(!page.lines().any(|l| l.starts_with('.') && l.len() == 1));
    }
}
