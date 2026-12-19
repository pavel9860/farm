//! The commented default config file.
//!
//! Lines starting with `##` explain; lines starting with `# ` are examples
//! that can be uncommented as they are. The active settings equal
//! [`Config::default`](super::Config::default).

use super::{ACTIONS, EDITOR_ACTIONS, VIEWER_ACTIONS};

const HEAD: &str = r##"## farm configuration (TOML).
##
## Every setting is optional; the values below are the defaults. A key
## farm does not know is reported as a warning, an invalid value as an
## error that leaves that one setting at its default. Check this file with
## `farm --check-config`; edit it from farm with F9 > Edit config, which
## reloads it when the editor exits.

[ui]
## Colour theme: {themes}.
## `--theme` and $FARM_THEME take precedence over this setting.
theme = "darcula"
## Date column and info line format, strftime style: %Y year, %m month,
## %d day, %H hour, %M minute, %b month name, %a weekday, %p AM/PM.
## The column is as wide as the longest date this format produces.
date_format = "%Y-%m-%d %H:%M"
## Show hidden files when farm starts (Ctrl+H toggles).
show_hidden = false
## Panel view when farm starts: brief, full, wide or detailed.
default_view = "full"
## Panel sort order when farm starts: name, extension, modified, size or
## unsorted; sort_reverse flips it.
default_sort = "name"
sort_reverse = false
## Ask before deleting permanently (Shift+F8, Shift+Del).
confirm_delete = true
## Ask before moving to the trash (F8).
confirm_trash = true
## Open quick view (Ctrl+Q) when farm starts.
quick_view_on_start = false
## Built-in keymap: "far" or "vim". "vim" adds, while the command line
## is empty: j/k cursor down/up, h parent folder, l open, gg/G first/last
## entry, / quick search (g followed by another character types both).
## Once the command line holds text every key types; to start a command
## with j, k, h, l, G or /, type a space first (leading spaces are
## ignored when the command runs).
keymap = "far"

[jobs]
## Run copy and move jobs one at a time (faster on a single disk).
serial = true

[viewer]
## Highlight the syntax of source files in the viewer (F3) and quick view
## (Ctrl+Q); F5 in the viewer toggles it. Very long lines (minified
## files) are shown plain.
syntax = true
## Files larger than this are shown without highlighting. A number of
## bytes, or a string with K, M or G.
syntax_max_size = "256M"

[preview]
## Images in quick view: "auto" uses the terminal's graphics protocol
## (kitty, iTerm2 or sixel) when the terminal is known to have one and
## half-block characters otherwise; "halfblocks" always uses half blocks;
## "kitty", "iterm2" or "sixel" force that protocol; "off" shows images
## as files. Formats: PNG, JPEG, GIF (first frame), WebP, BMP.
images = "auto"

[safety]
## Folders farm will not delete, trash or move away, and nothing below
## them either ("~" is your home folder). Your home folder, its parents
## and the filesystem root are always protected. This guards farm's own
## operations only; it does not stop other programs.
protect = []
## Checkpoints (Ctrl+F10) snapshot a folder so you can see and undo what
## other programs changed. Stored here; empty uses farm's data folder.
## Keep it outside the folders you snapshot, ideally on the same disk
## (files that are not copied are hard-linked).
checkpoint_dir = ""
## Checkpoints kept per folder; the oldest are removed.
checkpoints_keep = 5
## Files smaller than this are copied; larger ones are hard-linked, which
## keeps them if deleted but not if rewritten in place. A number of
## bytes, or a string with K, M or G.
checkpoint_copy_below = "1M"
## Names a checkpoint skips wherever they occur.
checkpoint_ignore = ["target", "node_modules"]

[panel]
## Inside a git work tree, show each entry's git status (Full, Wide and
## Detailed views get a column, Brief view a mark after the name; folders
## sum up their contents) and the current branch in the panel title.
## Needs `git` on PATH.
git_status = true

## What Enter does on a file. Later entries win over earlier ones and over
## the built-in rule that opens text files in the viewer; files no rule
## matches go to the system's default application. `action` is "view"
## (built-in viewer), "system" (default application) or
## { command = "..." }; a command without placeholders gets {file}
## appended.
##
## Masks: `*` any run of characters, `?` one character, `[a-z]` a class;
## separate patterns with commas; `|` starts exclusions ("*|*.bak").
##
## Placeholders in commands (each replaced by a shell-quoted value):
##   {file}   path of the file under the cursor
##   {files}  paths of the selected files, or the cursor file
##   {name}   file name of the cursor file
##   {stem}   that name without its extension
##   {ext}    its extension, without the dot
##   {dir}    the active panel's directory
##   {other}  the other panel's directory
## Commands run through $SHELL (cmd.exe on Windows) in the active panel's
## directory.
#
# [[associations]]
# mask = "*.md,*.txt"
# action = "view"
#
# [[associations]]
# mask = "*.pdf,*.png,*.jpg"
# action = "system"
#
# [[associations]]
# mask = "*.md"
# action = { command = "glow -p {file}" }

## Colours for file names. Later entries win; the selection and cursor
## colours still take precedence. `fg` is "#rrggbb" or one of black, red,
## green, yellow, blue, magenta, cyan, white, gray and bright-red …
## bright-white.
#
# [[highlight]]
# mask = "*.rs"
# fg = "#dea584"
#
# [[highlight]]
# mask = "*.zip,*.tar,*.gz,*.xz,*.zst,*.7z"
# fg = "bright-red"
# bold = true

## The F2 user menu. Enter or the entry's `key` runs the highlighted
## entry; `confirm = true` asks first. Commands take the placeholders
## listed above.
#
# [[menu]]
# key = "1"
# label = "Disk usage of the selection"
# command = "du -sh {files}"
#
# [[menu]]
# key = "z"
# label = "Zip the selection into the other panel"
# command = "zip -r {other}/archive.zip {files}"
# confirm = true

## Key bindings: "chord" = "action", laid over the built-in keymap (F1
## lists the keys in effect). Chords are modifiers joined with `+`:
## ctrl, alt, shift, then a key (a character, F1–F24, enter, esc, tab,
## backspace, delete, insert, home, end, pageup, pagedown, up, down, left,
## right, space, plus, minus). Printable keys need ctrl or alt; an
## alt+letter not bound here starts quick search. A chord bound here
## replaces what it did; the action's other keys keep working. "none"
## unbinds a chord. A chord given twice: the later entry wins. While the
## command line holds text, enter, backspace, delete, home, end, left and
## right edit it whatever they are bound to. Terminals without the kitty
## keyboard protocol send ctrl+m as enter, ctrl+i as tab and ctrl+[ as
## esc; `farm --check-config` warns about such chords.
## Actions: {actions}.
#
# [keys]
# "ctrl+r" = "refresh"
# "alt+u" = "user_menu"

## The built-in editor (F4) has its own table, same chord syntax. Only
## commands are bindable; cursor keys, enter, backspace, delete, tab and
## typing always act as written. "none" unbinds a chord.
## Actions: {editor_actions}.
#
# [editor_keys]
# "ctrl+d" = "delete_line"

## The built-in viewer (F3), same rules. A bare f also toggles follow.
## Actions: {viewer_actions}.
#
# [viewer_keys]
# "ctrl+w" = "toggle_wrap"
"##;

/// The default config file with comments, listing `themes` and every
/// action name.
pub fn default_config_text(themes: &[&str]) -> String {
    HEAD.replace("{themes}", &wrap_list(themes, "## Colour theme: ".len()))
        .replace("{actions}", &wrap_list(ACTIONS, "## Actions: ".len()))
        .replace(
            "{viewer_actions}",
            &wrap_list(VIEWER_ACTIONS, "## Actions: ".len()),
        )
        .replace(
            "{editor_actions}",
            &wrap_list(EDITOR_ACTIONS, "## Actions: ".len()),
        )
}

/// `items` joined by ", ", broken into `##` comment lines of at most 76
/// characters; the first line already holds `indent` characters.
fn wrap_list(items: &[&str], indent: usize) -> String {
    let mut out = String::new();
    let mut line_len = indent;
    for (i, item) in items.iter().enumerate() {
        let piece = if i + 1 == items.len() {
            (*item).to_owned()
        } else {
            format!("{item},")
        };
        if line_len + piece.len() + 1 > 76 && i > 0 {
            out.push_str("\n##  ");
            line_len = 4;
        } else if i > 0 {
            out.push(' ');
            line_len += 1;
        }
        out.push_str(&piece);
        line_len += piece.len();
    }
    out
}
