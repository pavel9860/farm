# farm

A keyboard-first, dual-pane terminal file manager in the Far Manager /
Norton Commander tradition, written in Rust for Linux, macOS and Windows.

Two panels side by side, a command line under them, F-keys for everything —
and nothing ever blocks: copying, moving, deleting, searching, folder sizes
and previews run in the background and can be cancelled, the panels follow
changes on disk as they happen, and deleting moves to the trash, with Ctrl+Z
to undo.

**Version 1.0.0-rc.1** (release candidate). What is built, planned and cut
is in [`plan/PLAN.md`](plan/PLAN.md); changes are in
[`CHANGELOG.md`](CHANGELOG.md).

## Features

- **Far keys by default** (F1–F10, Ctrl+O/P/Q/U, gray + − *, Alt+F7, Alt+F1/F2
  …), remappable in the config, with an optional vim preset.
- **Background jobs** for copy, move, delete, trash, extract and pack, run one
  at a time by default, with progress, conflicts and cancel (F12).
- **Safe by default**: trash (freedesktop.org trash on Linux, Recycle Bin on
  Windows, Trash on macOS), no-clobber renames, undo of trash, move, rename
  and new folder, delete that never follows symlinks or crosses mounts.
- **Live panels** that watch the filesystem (with a polling fallback), views
  Brief / Full / Wide / Detailed, sorting, filters, mouse.
- **Quick view** (Ctrl+Q) with syntax highlighting and images (kitty, iTerm2,
  sixel or half blocks); a streaming viewer (F3) for multi-gigabyte files,
  with hex, wrap, search and follow.
- **Archives as folders**: zip, tar, tar.gz/bz2/xz/zst in pure Rust, 7z and
  rar through 7-Zip or bsdtar, nested archives, extract and create as jobs.
- **Git status column** and branch in the panel title.
- **Power tools**: find files and panelize the results, multi-rename with
  preview and undo, rename in `$EDITOR`, folder compare and sync, checksums,
  attributes, links, folder sizes, bookmarks, a frecency jump box with
  zoxide import, a folder tree, a user menu.
- **Checkpoints and changes** (for when another program, such as a coding
  agent or a script, works in a folder): Ctrl+F10 snapshots the folder
  outside it (small files copied, big ones hard-linked), Ctrl+F11 lists what
  was added, modified or deleted since, Enter shows the diff, F5 puts the
  checkpoint's version back (newer files go to the trash first). Alt+F3 diffs
  the file under the cursor against git HEAD or a checkpoint. `[safety]
  protect` makes farm refuse to delete, trash or move away chosen folders;
  your home folder and its parents are always protected. These guard farm's
  own operations and record what others did; they do not stop other programs.
- **One small binary** (about 8.5 MB), one optional TOML config file.

## Install

### From source

Needs Rust 1.97 or newer ([rustup](https://rustup.rs)):

```sh
git clone <repository-url> farm && cd farm
cargo install --path tui --locked
```

This installs the `farm` binary into `~/.cargo/bin`. A checkout is needed:
the crates are not published on crates.io.

### Release binaries

Tagged versions are built by `.github/workflows/release.yml`: a static
Linux binary (musl) for x86_64 and aarch64, a universal macOS binary and a
Windows x86_64 binary. Each archive holds `farm` (`farm.exe`), the man page,
shell completions, this README and the changelog. Unpack it and put `farm`
on your `PATH`.

### Packages

Templates for Homebrew, Scoop and winget are in [`packaging/`](packaging/);
none is published yet. A Debian package can be built with
[cargo-deb](https://github.com/kornelski/cargo-deb):
`cargo build --release -p farm-tui && cargo deb -p farm-tui --no-build`.

### Man page and completions

```sh
# man page
install -Dm644 doc/farm.1 ~/.local/share/man/man1/farm.1
# bash
farm --completions bash > ~/.local/share/bash-completion/completions/farm
# zsh (a directory on your $fpath)
farm --completions zsh > ~/.zfunc/_farm
# fish
farm --completions fish > ~/.config/fish/completions/farm.fish
```

### Optional tools

farm works without any of these; each adds something:

| Tool | Adds |
|---|---|
| `git` | the git status column and branch |
| `zoxide` | its database in the jump box (Ctrl+G, `z`) |
| 7-Zip (`7zz`, `7z`, `7za`) or `bsdtar` | browsing 7z and rar archives |
| `$VISUAL` / `$EDITOR` | F4 and rename in the editor (default `vi`, `notepad` on Windows) |
| `xdg-open` (Linux) | opening files with their default application |

## Quick start

```sh
farm                 # both panels in the current folder
farm ~/src ~/tmp     # left and right panel folders
```

- Tab switches panels; arrows, PgUp/PgDn, Home/End move; Enter opens a
  folder or a file; Ctrl+PgUp goes up.
- Type anything to use the command line; Enter runs it in the active
  panel's folder. Ctrl+O shows the terminal behind the panels.
- Insert (or Shift+Down) selects; gray + and − select by mask.
- F5 copies and F6 moves the selection to the other panel, F7 makes a
  folder, F8 moves to the trash, Ctrl+Z undoes it.
- F3 views, Ctrl+Q shows a quick view in the other panel, Alt+F7 finds files.
- F1 lists every key as it is bound now; F9 opens the menus; F10 quits.

## Keys

**F1 is the key reference**: it is generated from the keymap in effect,
including your `[keys]` changes, and marks with `*` the chords that need a
terminal with the kitty keyboard protocol. `man farm` lists the built-in
keymap. The essentials:

| Key | Action |
|---|---|
| F1 / F2 / F9 / F10 | help / user menu / menus (Shift+F9 too) / quit (Shift+F10 too) |
| F3 / F4 | view / edit |
| F5 / F6 / Shift+F6 | copy / move / rename |
| F7 / F8 / Shift+F8 | make folder / trash (the dialog also offers Delete permanently) / delete permanently (Shift+Del too) |
| Backspace | parent folder (edits the command line when it has text) |
| Ctrl+Z | undo the last trash, move, rename or new folder |
| F12 | background jobs |
| Alt+F1 / Alt+F2 | drives or mount points for the left / right panel |
| Alt+F7 | find files |
| Alt+F10 | folder tree |
| Ctrl+B / Ctrl+G | bookmarks / jump to a frequently used folder |
| Ctrl+Q / Ctrl+P / Ctrl+O | quick view / hide the other panel / user screen |
| Ctrl+H | show or hide hidden files |
| Ctrl+1..4 | Brief / Full / Wide / Detailed view |
| Ctrl+F3..F7 | sort by name / extension / time / size / unsorted |
| Ctrl+F9 | compare folders |
| Ctrl+F10 / Ctrl+F11 | checkpoint this folder / changes since it |
| Alt+F3 | diff the file under the cursor |
| Shift+F1 | pack the selection into an archive |
| Alt+letter | quick search |

## Configuration

farm reads one TOML file, the first that exists of:

| Platform | Location |
|---|---|
| any | `$FARM_CONFIG` (only this file when set) |
| Linux, BSD | `$XDG_CONFIG_HOME/farm/config.toml`, `~/.config/farm/config.toml` |
| macOS | `$XDG_CONFIG_HOME/farm/config.toml`, `~/Library/Application Support/farm/config.toml`, `~/.config/farm/config.toml` |
| Windows | `%APPDATA%\farm\config.toml` |

Without a file every setting has its default. **F9 → Edit config** opens the
file in `$VISUAL`/`$EDITOR` (creating it from the commented default at the
first location if there is none) and reloads it when the editor exits; a
file with errors is reported and the previous settings stay in effect.

A broken file never stops farm: syntax errors mean all defaults, an invalid
value means that one setting keeps its default, and an unknown key is a
warning. Problems are listed with line and column in a message box at
startup and by `farm --check-config` (exit status 1 on errors).
`farm --print-default-config` prints the file below. `--theme` and
`$FARM_THEME` take precedence over `ui.theme`.

Placeholders in `[[menu]]` and association commands, each replaced by a
shell-quoted value (any other `{...}` is left as written):

| Placeholder | Value |
|---|---|
| `{file}` | path of the file under the cursor |
| `{files}` | paths of the selected files, or the cursor file |
| `{name}` | file name of the cursor file |
| `{stem}` | that name without its extension |
| `{ext}` | its extension, without the dot |
| `{dir}` | the active panel's directory |
| `{other}` | the other panel's directory |

A command that needs a file refuses to run when there is none (cursor on
`..`), and file names that are not valid Unicode are refused rather than
passed on altered.

Keys: the panels screen uses one keymap, the Far bindings (F1 lists them
as they are in effect) with the `[keys]` entries laid over them. A chord
bound in `[keys]` replaces what it did before; the action keeps its other
keys. `"chord" = "none"` unbinds a chord. A chord given twice is a
warning and the later entry wins. Printable keys can't be bound (they type
into the command line); an Alt+letter not bound starts quick search, and
while the command line holds text, Enter, Backspace, Delete, Home, End,
Left and Right edit it whatever they are bound to. `--check-config` warns
about chords that terminals without the kitty keyboard protocol can't
send (Ctrl+M arrives as Enter, Ctrl+I as Tab, Ctrl+[ as Esc, Ctrl+Shift+
letter as Ctrl+letter).

`ui.keymap = "vim"` adds vim-style keys that act only while the command
line is empty: `j`/`k` cursor down/up, `h` parent folder, `l` open, `gg`
/`G` first/last entry, `/` quick search. Every other key types as usual
(`g` followed by another character types both, so `git` just works), and
once the command line holds text every key types. To start a command with
`j`, `k`, `h`, `l`, `G` or `/`, type a space first (leading spaces are
ignored when the command runs).

<details>
<summary>The default configuration (<code>farm --print-default-config</code>)</summary>

```toml
## farm configuration (TOML).
##
## Every setting is optional; the values below are the defaults. A key
## farm does not know is reported as a warning, an invalid value as an
## error that leaves that one setting at its default. Check this file with
## `farm --check-config`; edit it from farm with F9 > Edit config, which
## reloads it when the editor exits.

[ui]
## Colour theme: darcula, dark-umber, grayscale, mac-console, dos,
##  claude-light, claude-dark.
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
## Actions: none, help, user_menu, view, edit, edit_external, copy,
##  copy_here, move, rename, mkdir, find, trash, delete, options, quit,
##  jobs, command_history, folder_history, edit_config, commands, refresh,
##  switch_panel, swap_panels, toggle_inactive, fullscreen, quick_view,
##  user_screen, toggle_hidden, view_brief, view_full, view_wide,
##  view_detailed, sort_name, sort_extension, sort_modified, sort_size,
##  unsorted, cursor_up, cursor_down, cursor_left, cursor_right, page_up,
##  page_down, cursor_home, cursor_end, open, enter_dir, go_parent, go_root,
##  quick_search, select, select_up, select_mask, deselect_mask,
##  invert_selection, cancel, insert_name, insert_left_path,
##  insert_right_path, history_prev, history_next, delete_word, bookmarks,
##  jump, tree, undo, multi_rename, editor_rename, attributes, link,
##  compare, checkpoint, changes, diff, archive_add, connect,
##  set_bookmark_0, set_bookmark_1, set_bookmark_2, set_bookmark_3,
##  set_bookmark_4, set_bookmark_5, set_bookmark_6, set_bookmark_7,
##  set_bookmark_8, set_bookmark_9, drive_left, drive_right.
#
# [keys]
# "ctrl+r" = "refresh"
# "alt+u" = "user_menu"

## The built-in editor (F4) has its own table, same chord syntax. Only
## commands are bindable; cursor keys, enter, backspace, delete, tab and
## typing always act as written. "none" unbinds a chord.
## Actions: none, save, quit, undo, redo, delete_line, select_all, copy,
##  cut, paste, toggle_syntax, next_encoding, previous_encoding,
##  trim_whitespace, find, find_next, options.
#
# [editor_keys]
# "ctrl+d" = "delete_line"

## The built-in viewer (F3), same rules. A bare f also toggles follow.
## Actions: none, quit, toggle_wrap, toggle_hex, toggle_syntax, follow,
##  find, find_next, find_previous.
#
# [viewer_keys]
# "ctrl+w" = "toggle_wrap"
```

</details>

## Archives

Enter on an archive (or Ctrl+PgDn on any file) opens it as a read-only
folder; `..` at its top leaves onto the archive file. zip, tar,
tar.gz/.tgz, tar.bz2, tar.xz and tar.zst, and single `.gz`, `.bz2`, `.xz`
and `.zst` files are read in pure Rust; 7z and rar need 7-Zip (`7zz`, `7z`
or `7za`) or `bsdtar` on `PATH`. Archives inside archives open the same way.

Inside an archive F3 and quick view show an entry (read into a temporary
copy; Esc cancels), and F5 extracts the selection to the other panel as a
background job. Shift+F1 packs the selection into a new zip, tar.gz or
tar.zst archive. Entry names that would escape the destination (`../`,
absolute paths) are refused, and size and ratio limits stop archive bombs.
Archives are not modified in place.

## Previews

Quick view (Ctrl+Q) shows the file under the cursor in the other panel:
text with syntax highlighting, folders with their item count and the size
of the files directly inside, images as pictures.
The viewer (F3) streams files of any size; F2 wraps, F4 switches to hex, F5
toggles highlighting, F7 searches, F follows a growing file.

Highlighting covers the languages bundled with syntect; very long lines and
files over `[viewer] syntax_max_size` are shown plain. Images (PNG, JPEG,
GIF, WebP, BMP) are drawn with the graphics protocol the terminal says it
supports: at startup farm asks it (kitty, iTerm2 or sixel). A terminal that
does not answer, or has no graphics (a VTE terminal with sixel switched off,
tmux without passthrough), gets quadrant-block characters (2×2 pixels per cell) in quick view, and F3 on an
image opens the desktop's image viewer instead (set `[preview] images =
"halfblocks"` to keep F3 in the terminal). `[preview] images` forces a
protocol, half blocks, or off.

## Git status column

Inside a git work tree, the Full, Wide and Detailed views get a status
column (Brief view a mark after the name), folders sum up their contents,
and the panel title shows the branch. farm runs
`git status --porcelain=v2 -z` in the background with a 3-second timeout
and with repository-local filter commands blanked, so opening an untrusted
repository runs nothing from it. Turn it off with `[panel] git_status =
false`.

## Drives and mount points

Alt+F1 and Alt+F2 open a menu of places for the left or right panel: your
home folder, then the drive letters on Windows, the mounted filesystems on
Linux (system and pseudo filesystems such as `/proc` and `/run` left out;
`/run/media` kept for removable drives), and `/` plus the volumes in
`/Volumes` on macOS. Press Enter or the entry's key (a drive letter or a
digit); Alt+F1/Alt+F2 in the menu switch it to the other panel.

## Changing the shell's directory on exit

`farm --cwd-file PATH` writes the active panel's directory to `PATH` when
farm quits. A small shell function turns that into "cd to where I was
in farm". The file holds the bare path with no trailing newline.

bash or zsh (`~/.bashrc`, `~/.zshrc`):

```sh
farm() {
    local tmp dir
    tmp=$(mktemp) || return
    command farm --cwd-file "$tmp" "$@"
    local rc=$?
    dir=$(cat -- "$tmp")
    rm -f -- "$tmp"
    if [ -n "$dir" ] && [ -d "$dir" ] && [ "$dir" != "$PWD" ]; then
        cd -- "$dir" || return
    fi
    return $rc
}
```

fish (`~/.config/fish/functions/farm.fish`):

```fish
function farm
    set -l tmp (mktemp); or return
    command farm --cwd-file $tmp $argv
    set -l code $status
    set -l dir (cat -- $tmp)
    rm -f -- $tmp
    if test -n "$dir" -a -d "$dir" -a "$dir" != "$PWD"
        cd -- $dir
    end
    return $code
end
```

## Platform notes

- **Windows**: the trash is the Recycle Bin (undoing a trash is not
  available there; undoing moves, renames and new folders is); files with the hidden or system attribute are hidden
  until Ctrl+H; commands run through `%COMSPEC%` (cmd.exe); long paths work
  through the standard library's `\\?\` handling.
- **macOS**: the trash is the Finder Trash (moved there without Finder's
  "Put Back" record); entries flagged hidden (`chflags hidden`) are hidden
  like dot files; `.DS_Store` files are ordinary dot files. File names are
  compared without regard to case in folder compare, as APFS does by default.
- **Linux**: trash follows the freedesktop.org specification, including
  per-volume trash folders, and supports undo.

## Troubleshooting

**Some Ctrl chords do nothing.** Terminals without the kitty keyboard
protocol cannot send Ctrl+M (it arrives as Enter), Ctrl+I (Tab), Ctrl+[
(Esc), `Ctrl+\` or Ctrl+Shift+letter. F1 marks these keys with `*`; every
such action is also in the F9 menus (Commands), and you can bind other keys
in `[keys]`. The protocol works in kitty, foot, WezTerm, Ghostty, Alacritty
and recent iTerm2; `farm --check-config` warns when `[keys]` uses a chord
other terminals cannot send.

**Stray characters or broken keys after starting farm.** farm asks the
terminal whether it understands the kitty keyboard protocol. A terminal or
multiplexer that misreads the request can be told to skip it with
`FARM_NO_KBD_PROTOCOL=1`.

**tmux or screen.** Run with `set -g extended-keys on` (tmux 3.2+) to pass
more key combinations through. Images fall back to half blocks inside tmux
and screen (graphics protocols need passthrough). Alt+F-keys may need
`set -g xterm-keys on` in older tmux versions.

**Images look blocky.** farm only uses a graphics protocol the terminal
reports at startup (see Previews). Set `[preview] images =
"kitty"`, `"iterm2"` or `"sixel"` to force one if your terminal supports it.

**Alt+F1 / Alt+F2 open the desktop menu.** Some desktops (GNOME, some window
managers) keep these keys. Bind `drive_left` and `drive_right` to other
chords in `[keys]`.

**No colours, or the wrong ones.** `NO_COLOR` turns colour off; truecolor is
used when `COLORTERM` is `truecolor` or `24bit`, 256 colours when `TERM`
contains `256color`, 16 colours otherwise. Pick a theme with `--theme`,
`FARM_THEME` or `ui.theme`.

**A network folder does not update.** Watching falls back to polling, and
some network filesystems report no changes at all; Ctrl+R re-reads both
panels.

**The jump box is slow to fill or shows unwanted folders.** Set
`FARM_NO_ZOXIDE=1` to stop importing zoxide's database.

## Environment variables

| Variable | Effect |
|---|---|
| `FARM_CONFIG` | config file to use instead of the platform location |
| `FARM_THEME` | colour theme when `--theme` is not given |
| `FARM_NO_ZOXIDE` | non-empty: do not import zoxide's database |
| `FARM_NO_KBD_PROTOCOL` | non-empty and not `0`: do not enable the kitty keyboard protocol |
| `NO_COLOR`, `COLORTERM`, `TERM` | colour depth (and keyboard/image protocol detection) |
| `VISUAL`, `EDITOR` | editor for F4, rename in editor, Edit config |
| `SHELL` (`COMSPEC` on Windows) | shell for the command line, user menu and associations |
| `FARM_BUILD_COMMIT` | build time only: commit shown by `--version` when building without `.git` |

`man farm` describes every variable farm reads.

## Building and testing

See [`CONTRIBUTING.md`](CONTRIBUTING.md): `cargo fmt --all`,
`cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace` must pass; the PTY smoke test drives the real
binary in a pseudo-terminal.

## Project layout

```
core/       farm-core: no terminal I/O. Jobs (copy/move/delete/trash,
            extract/pack), panel model, viewer, watcher, find, config,
            VFS and archives, git status, drives, platform helpers.
tui/        farm-tui, the `farm` binary: App state machine (app/),
            rendering (ui/), keymap, terminal guard, event loop.
doc/        farm.1 and shell completions (generated; see CONTRIBUTING.md).
packaging/  Homebrew, Scoop and winget templates.
plan/       PLAN.md: feature decisions, phases, progress, known gaps.
research/   user research behind the plan.
spec/       the original v0.1 specification.
```

## License

Apache License 2.0; see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE).
Contributions are accepted under the same license (section 5 of the license).

## Acknowledgments

Behaviour and feature scope are informed by Far Manager (Eugene Roshal /
Far Group) and far2l (elfmz and contributors), used as reference material
for behaviour and bug history, not as a source dependency.
