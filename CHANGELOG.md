# Changelog

All notable changes to farm. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/). Development ran in phases
(see `plan/PLAN.md`); entries before the first release are grouped by phase.

## Unreleased

- The F8 dialog offers Trash, Delete permanently and Cancel; Shift+F9 opens the options menu, Shift+F10 quits, Backspace goes to the parent folder; F9 opens the options menu in the editor.
- PDF text is read through the fonts' ToUnicode maps (pdf_oxide replaces pdf-extract), so PDFs from Word and calibre no longer show "no text found" or garbage, and a 190-page book is extracted in about 0.12 s (1.6 s with the library's own text assembly). The release binary grew to about 19 MB; the size budget is now 20 MiB.

- Images: the graphics protocol is chosen by asking the terminal at startup (device attributes and cell size) instead of guessing from environment variables. Terminals without one (Ptyxis and GNOME Terminal ship with sixel off) get quadrant blocks in quick view, twice the horizontal detail of half blocks, and F3 on a local image opens the desktop image viewer when there is a desktop session.
- Licensed under the Apache License 2.0 (`LICENSE`, `NOTICE`); community files (code of conduct, security policy, issue and pull request templates, Dependabot).
- Checkpoints (Ctrl+F10): a snapshot of the active folder kept outside it, with small files copied and larger ones hard-linked. Ctrl+F11 lists what was added, modified or deleted since (Enter: diff, Space: mark, F5: restore; newer files go to the trash first). Alt+F3 diffs the file under the cursor against git HEAD, or the newest checkpoint. Settings in `[safety]`.
- `[safety] protect`: farm refuses to delete, trash or move away the listed folders and everything below; the home folder, its parents and the filesystem root are always protected.
- The editor opens files and re-encodes them (F8) on a worker; a slow read shows the panels with "Esc cancels".

- F3 and quick view on documents (PDF, docx, xlsx, pptx, odt, ods, odp): their text is extracted in the background and shown like a text file. F3 on an image shows it full screen; Space/Backspace step through the folder's images.
- Editor encodings: UTF-16 (with or without BOM), Windows-1250/1251/1252, KOI8-R, Shift_JIS, GBK, EUC-KR and Latin-1; F8 / Shift+F8 reload the file as the next / previous one. Tab inserts a tab in tab-indented files; Ctrl+T trims trailing whitespace.

- Built-in editor on F4: files up to 256 MiB, selection (Shift+arrows, Ctrl+A), copy/cut/paste, find and replace (one by one or all), syntax highlighting (F5 toggles), undo/redo, atomic save keeping line ends, BOM and permissions. Files that are not UTF-8, or binary, open byte for byte as Latin-1 and save unchanged. Shift+F4 (`edit_external`) still opens `$VISUAL`/`$EDITOR`.
- CI configuration is checked by `tui/tests/ci_config.rs`; clippy deprecation noise from `filetime` is silenced locally.

- Full screen (Alt+Enter or Ctrl+F, `fullscreen` action): the active panel fills the terminal, no bars.
- The F-key bar is gone from the panel screen; panels gain a row.

## [1.0.0-rc.1] — unreleased

First release candidate. Everything below phase 7 was built in phases 0–6.

### Phase 7: platform and release preparation

- **Drive menu.** Alt+F1 / Alt+F2 open a drive menu for the left / right
  panel: drive letters with their type on Windows, mounted filesystems
  (from `/proc/self/mountinfo`, pseudo and system mounts left out) on
  Linux, `/` and `/Volumes` on macOS, the home folder first. Enter or the
  entry's key opens it in that panel and makes the panel active. New
  actions `drive_left` and `drive_right`.
- **Windows.** Files with the system attribute count as hidden, like Far's
  "hidden and system files"; canonical paths drop the `\\?\` prefix where
  it means nothing (so symlink-cycle detection in the tree view works);
  files open with `ShellExecuteW` instead of `cmd /C start` (names with
  `&` or `^` were parsed by cmd.exe); drive listing through
  `GetLogicalDrives`/`GetDriveTypeW` without touching the disks.
- **macOS.** Trash goes through `NSFileManager` (no Finder automation
  prompt, no sound); entries flagged hidden (`chflags hidden`, as on
  `~/Library`) count as hidden. `.DS_Store` gets no special treatment: it is
  a dot file, hidden until Ctrl+H, and copied like any other file.
- **Case-insensitive file systems.** Folder compare (Ctrl+F9) and its
  selection match names that differ only in case on Windows and macOS; a
  folder that holds two names differing only in case (a case-sensitive
  volume) is compared exactly.
- **Version.** 1.0.0-rc.1 for both crates; `farm --version` shows the git
  commit it was built from (`FARM_BUILD_COMMIT` overrides it for builds from
  a source archive).
- **Shell completions.** `farm --completions bash|zsh|fish`; the scripts are
  also in `doc/completions/`.
- **Man page.** `doc/farm.1`, generated from the option table and the
  built-in keymap; a test keeps it current.
- **Packaging.** `cargo install --path tui`; cargo-deb metadata; Homebrew,
  Scoop and winget templates in `packaging/`; a release workflow that builds
  static musl binaries for Linux x86_64 and aarch64, a universal macOS binary
  and a Windows x86_64 binary (static CRT) and uploads them as workflow
  artifacts. CI runs a musl release build and checks that the release binary
  starts.
- **Cross-platform hygiene.** `cargo clippy --all-targets -D warnings` is
  clean for Windows (gnu and msvc), macOS (x86_64 and aarch64) and Linux musl
  as well as Linux gnu.
- Docs: README rewritten (install, quick start, archives, previews, git
  column, troubleshooting), this changelog, CONTRIBUTING.md.

### Phase 6: previews and git (2026-12-18)

- Syntax highlighting (syntect) in the viewer and quick view, computed on a
  worker thread with bounded checkpoints; F5 in the viewer toggles it;
  `[viewer] syntax`, `syntax_max_size`.
- Image previews in quick view through ratatui-image: kitty, iTerm2 and
  sixel where the terminal is known to support them, half blocks otherwise;
  PNG, JPEG, GIF, WebP, BMP with decode limits; `[preview] images`.
- Git status column and branch in the panel title (`git status
  --porcelain=v2 -z`, 3 s timeout, repository-local filter commands
  blanked); folders sum up their contents; `[panel] git_status`.

### Phase 5a: VFS and archives (2026-12-18)

- VFS layer (`Location`, `Backend`), archive index with entry-name hardening
  and archive-bomb limits.
- Archives open as read-only folders: zip, tar, tar.gz/bz2/xz/zst and single
  compressed files in pure Rust; 7z and rar through an installed 7-Zip
  (`7zz`, `7z`, `7za`) or `bsdtar`; archives inside archives; `..` leaves
  onto the archive file.
- F3 and quick view of archive entries via temporary copies; F5 extracts as a
  background job; Shift+F1 creates zip, tar.gz or tar.zst archives.

### Phase 4: power-user operations (2026-12-17)

- Multi-rename (template, regex, case; live preview; undo) and rename in
  `$EDITOR`.
- Folder compare (size+time, size, content) with synchronisation preview and
  apply; one-sided copies never replace anything.
- Checksums (SHA-256, SHA-1, MD5, BLAKE3; create and verify `sha256sum`
  files, refusing paths outside the folder).
- Attributes dialog (permissions, owner, times; recursive through directory
  handles) and link creation (symbolic, relative, hard).
- Panelize find results into a temporary panel, bookmarks (Ctrl+B,
  Ctrl+Shift+digit), frecency jump box (Ctrl+G, `z`, `zi`) with zoxide
  import, folder tree (Alt+F10), persistent folder history.

### Phase 3: hardening and configuration (2026-12-17)

- Recursive delete through `openat`/`unlinkat` so a swapped-in symlink cannot
  redirect it; never descends into a filesystem mounted inside the tree.
- Undo journal for trash, move, rename and new folder (Ctrl+Z), never
  replacing anything; F12 lists the history.
- Background folder sizes with an mtime-checked cache (F3 on folders).
- Viewer search on a worker thread with progress and cancel.
- TOML config: theme, date format, view and sort defaults, confirmations,
  associations, highlight groups, user menu (F2), `[keys]` over the Far
  keymap with a vim preset; `--check-config`, `--print-default-config`,
  F9 → Edit config with reload.
- First frame drawn before the keyboard-protocol query; CI on Linux, macOS
  and Windows with a release size gate.
- An adversarial review fixed 15 bugs (undo of rename chains, sync
  overwriting files that appeared after compare, checksum path escapes,
  shell quoting under fish and zsh, delete descending into mounts, …).

### Phase 2: TUI shell (2026-12-16)

- The `farm` binary: two panels (stacked below 80 columns), Brief / Full /
  Wide / Detailed views, sort modes, filters, selection, quick view, the
  integrated command line with history and Ctrl+O user screen, mouse.
- Live folder watching with a polling fallback; seven themes with truecolor,
  256, 16 colours and `NO_COLOR`.
- Background job queue with progress, conflicts and cancel; trash by
  default; find files; file associations; `--cwd-file` for cd-on-exit.
- PTY smoke test that drives the real binary.

### Phase 1: core engine (2026-12-16)

- Job engine for copy, move, delete and trash (serial lane, conflict
  policies, cancel), freedesktop.org trash on Linux.
- Panel and navigation model, streaming viewer (multi-GB files, encodings,
  hex, search, follow), directory watcher.

### Phase 0: foundation (2026-12-16)

- Toolchain moved to rustc 1.97 and edition 2024; dependency audit; user
  research and the v2 plan.
