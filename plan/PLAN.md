# farm — full-app plan (v2, 2026-12-16)

Supersedes plan v0.1. Evidence: `research/user-needs-2026.md` (sources and confidence tags there).
Confidence tags: [high] primary source or verified in code/tests, [med] secondary or single source, [low] judgement.

## 1. Product definition

farm is a keyboard-first, dual-pane, orthodox file manager for the terminal (Far Manager / far2l
lineage), one Rust binary for Linux, macOS and Windows. Its edge over the 2023–26 TUI wave (yazi,
lf, nnn, superfile) is the two-panel Far workflow; its edge over Far/mc/far2l is that nothing ever
blocks the UI, it watches the filesystem live, and it is safe by default (trash, no-clobber, undo).

Design rules that came out of the research:
- Never block the UI: listing, copy/move/delete, search, preview, size calculation all run off the UI
  thread and are cancellable. This is the #1 complaint across every tool surveyed. [high]
- Serial copy queue by default (parallel copies to one disk are slower; mc #2240, TC forum). [high]
- Far keymap by default (F1–F10, Ctrl+O/P/Q, gray +/-/*, Alt+F7…), remappable later. [high]
- Delegate to external tools where users already prefer them: `$EDITOR` for editing, system opener
  for media/PDF/office, OS/rclone mounts for cloud and SMB/NFS. lf and nnn list these as deliberate
  non-features and users agree. [high]
- Small binary (release: 1.9 MB today; budget 15 MB TUI incl. previews). [high]

## 2. Feature decisions (every row of the old 62-row matrix, plus additions)

Status: ✅ built and tested · 🔜 planned phase N · ⏸ deferred past 1.0 · ✂ cut.

| Area | Feature | Decision | Phase | Reason |
|---|---|---|---|---|
| Panels | Dual-pane layout, vertical stack < 80 cols | ✅ keep | 2 | Identity |
| Panels | View modes Brief(3-col)/Full/Wide/Detailed | ✅ keep | 2 | Far staple; custom columns via config in P3 |
| Panels | Quick view (Ctrl+Q) | ✅ keep | 2 | Loved Far feature; images/syntax in P6 |
| Panels | Tree panel (Alt+F10) | 🔜 keep | 4 | Moderate value, cheap on top of core |
| Panels | Tabs per panel | ⏸ defer | — | lf: "better handled by terminal multiplexer"; Far has none |
| Panels | Sort modes (name natural/ext/size/mtime/unsorted, reverse) | ✅ keep | 2 | Custom sort groups ✂ |
| Panels | Filters (mask) | ✅ keep | 2 | |
| Panels | Integrated command line + Ctrl+O user screen | ✅ keep | 2 | Top-praised mc/Far feature; no persistent subshell (mc's #1 bug source) |
| Panels | Bookmarks / hotlist | 🔜 keep | 4 | |
| Panels | Folder + command history (Alt+F12/Alt+F8) | ✅ keep | 2 | |
| Panels | Frecency jump / zoxide integration | 🔜 add | 4 | A reason users cite for switching to yazi |
| Panels | Selection: toggle/mask/invert/all | ✅ keep | 2 | |
| Panels | Live external-change watch + highlight | ✅ keep | 2 | notify + poll fallback; manual Ctrl+R for NFS |
| Panels | Mouse (click, double-click, wheel) | ✅ add | 2 | superfile's top request |
| File ops | Copy/Move/Delete/Rename/MkDir | ✅ keep | 1–2 | |
| File ops | Background job queue, progress, cancel, conflicts | ✅ keep | 1–2 | #1 complaint; serial lane by default |
| File ops | Trash by default, permanent delete opt-in | ✅ add | 1–2 | freedesktop spec native; `trash` crate on mac/win |
| File ops | Undo (trash/move/rename) | 🔜 add | 3 | Replaces confirmations (spec §5.1); vifm/superfile asks |
| File ops | Multi-rename with preview + undo | 🔜 keep | 4 | TC's best-loved tool |
| File ops | Bulk rename via `$EDITOR` | 🔜 add | 4 | yazi/lf/nnn standard, cheap |
| File ops | Attributes/permissions dialog | 🔜 keep | 4 | ACL editing ✂ |
| File ops | Symlink/hardlink create | 🔜 keep | 4 | Copy already preserves links ✅ |
| File ops | Checksum compute/verify | 🔜 keep | 4 | |
| File ops | Recursive dir size (async, cached) | 🔜 keep | 3 | |
| File ops | Duplicate finder | ✂ cut | — | No demand found; fclones/czkawka exist |
| Viewer | Streaming text viewer, encodings, lossy marker | ✅ keep | 1–2 | Handles multi-GB files |
| Viewer | Hex view | ✅ keep | 1–2 | Hex *editing* ⏸ |
| Viewer | Search fwd/back, wrap, whole words, follow | ✅ keep | 1–2 | |
| Viewer | Syntax highlighting (viewer + quick view) | 🔜 keep | 6 | |
| Editor | Multi-file built-in editor | ⏸ defer | — | F4 = `$EDITOR` now; minimal built-in editor post-1.0 |
| Editor | Syntax highlighting, block select, undo/redo | ⏸ defer | — | Follows the editor |
| Archive | Browse archives as folders (zip, tar.*, 7z read) | 🔜 keep | 5 | Wanted even in modern FMs |
| Archive | Nested archives | 🔜 keep | 5 | Falls out of the VFS design |
| Archive | Create/extract as jobs | 🔜 keep | 5 | Modify-in-place ⏸ |
| Network | SFTP panel | 🔜 keep | 5 | far2l NetRocks, yazi 25.12 SFTP; security review required |
| Network | SSH remote exec | ⏸ defer | — | Command line over SFTP session later |
| Network | FTP/FTPS | ✂ cut | — | Obsolete; ~2 👍 demand |
| Network | Cloud object storage (S3/GCS/Azure/WebDAV) | ✂ cut | — | Use `rclone mount`; document it |
| Network | SMB/NFS panel | ✂ cut | — | OS mounts |
| Search | Find by name/content, background, cancel | ✅ keep | 2 | Regex mode 🔜 P4 |
| Search | Panelize find results | 🔜 keep | 4 | "worth the price of admission" (HN) |
| Search | Folder compare (select differing) | 🔜 keep | 4 | |
| Search | Folder sync preview/apply | 🔜 add | 4 | TC staple, built on compare + jobs |
| Search | File diff viewer | ⏸ defer | — | Launch configured diff tool instead |
| Search | Local semantic search | ✂ cut | — | Speculative, large deps |
| Automation | File associations on Enter | ✅ keep | 2 | Config-driven in P3 |
| Automation | User menu (F2) | 🔜 keep | 3 | |
| Automation | Macro recorder | ✂ cut | — | Keymap config + user menu cover it |
| Automation | Lua scripting / plugins | ⏸ defer | — | After config and VFS stabilise |
| Automation | Native plugin ABI | ✂ cut | — | XL cost, no stable Rust ABI |
| Config | Themes (7) + truecolor/256/16/NO_COLOR | ✅ keep | 2 | |
| Config | Config file (TOML): theme, keymap, associations, columns, date format | 🔜 add | 3 | Prerequisite for most of P4 |
| Config | Per-filetype highlight groups | 🔜 keep | 3 | |
| Config | Portable/exportable config | 🔜 keep | 3 | Single file, nothing else needed |
| Viewers | Image preview (kitty/iTerm2/sixel, halfblock fallback) | 🔜 keep | 6 | In quick view, not a separate viewer |
| Viewers | PDF / audio-video / docx viewers | ✂ cut | — | System opener; users want previews, not players |
| Viewers | Embedded web pane | ✂ cut | — | |
| Platform | TUI over SSH | ✅ keep | 2 | |
| Platform | GUI shell (webview) | ⏸ defer | — | Doubles the UI surface; no evidence of demand |
| Platform | Linux/macOS/Windows from one codebase | ✅ keep | 7 | Cross-target clippy clean, CI on 3 OSes; real-OS manual testing still owed |
| Platform | Size budget | ✅ keep | 7 | CI gate |
| Platform | Graceful degradation | ✅ keep | 2 | Watch→poll fallback, NO_COLOR, unknown terminals |
| Platform | cd-on-exit wrapper (`--cwd-file`) | ✅ add | 2 | yazi/nnn/lf convention |
| Platform | Packaging (deb, brew, scoop/winget, release workflow) | ✅ add | 7 | Templates + artifacts; nothing published |
| 2026 | Git status column | 🔜 keep | 6 | |
| 2026 | Vim keymap preset | 🔜 keep | 3 | Ships as a keymap config, not a mode |
| 2026 | Accessibility baseline | 🔜 keep (min) | 7 | NO_COLOR + no-animation; screen-reader mode ⏸ |
| 2026 | Change-provenance log (REV-003) | ✂ cut | — | Could only attribute its own ops; job log + undo instead |
| 2026 | Natural-language command layer (REV-004) | ⏸ defer | — | Possible plugin with preview-before-execute |
| 2026 | Zen mode (Ctrl+Z) | ✂ merged | 2 | Far already has Ctrl+P; old spec claim of "no precedent" was wrong [high] |

## 3. Phases

Each phase ends green: `cargo fmt`, `clippy -D warnings`, full test suite, PTY smoke test, plus an
independent adversarial review pass by an agent that did not write the code.

- **P0 Foundation — done.** Toolchain to rustc 1.97 / edition 2024 (all MSRV pins removed), audit, research.
- **P1 Core engine — done.** Job engine (copy/move/delete/trash, serial lane, conflicts, cancel),
  panel/navigation core, streaming viewer, DirWatcher. Adversarial review fixed 7 bugs.
- **P2 TUI shell (MVP daily driver, local FS) — done.** See §4 for what it includes.
- **P3 Hardening + configuration.** openat/unlinkat-based recursive delete (symlink-swap race);
  viewer search off the UI thread; TOML config (theme, keymap with Far default + vim preset,
  associations, columns, date format, confirmations, highlight groups); undo journal for trash/move/rename;
  async cached dir sizes; F2 user menu; startup without DA1 delay; CI workflow for 3 OSes.
- **P4 Power-user operations.** Multi-rename (template + regex + case, live preview, undo), bulk rename
  via `$EDITOR`, folder compare + sync preview/apply, checksums, attributes dialog, link creation,
  panelize, hotlist, frecency/zoxide jump, tree panel.
- **P5 VFS.** VFS trait; read-only archives (zip, tar, tar.gz/xz/bz2/zst, 7z via external tool),
  nested; extract/create as jobs; SFTP backend (russh, agent/key auth, known_hosts) with human review.
- **P6 Previews + dev.** Syntax highlighting, image preview in quick view (ratatui-image), git status column.
- **P7 Platform + release.** Windows/macOS polish (drives, Recycle Bin, FSEvents), packaging, size
  gate, docs/man page, license decision, 1.0.
- **Post-1.0.** Lua plugins, minimal built-in editor, tabs, GUI shell, NL layer.

## 4. Progress log

| Phase | Status | Tests | Notes |
|---|---|---|---|
| P0 | done | 89 (v0, still green on 1.97) | 9 defects found in v0 |
| P1 | done | 239 core | 3 parallel agents + adversarial review (7 bugs fixed) |
| P2 | done | 369 workspace | TUI agent; PTY smoke test drives the real binary |
| P3 | done | 573 workspace (P3+P4 merged) | 2 agents; openat delete, undo journal + Ctrl+Z, async dir sizes, background viewer search, DA1 fix, TOML config + --check-config, F2 user menu, F9 Edit config, CI for 3 OSes |
| P4 | done | (same run) | 2 agents; panelize, bookmarks, frecency/zoxide jump, tree, folder history, multi-rename, $EDITOR rename, compare/sync, checksums, attributes, links |
| P3 keymap | done | | one panels-screen keymap (Far defaults + `[keys]`, `none` unbinds, last duplicate wins), `ui.keymap = "vim"` (j/k/h/l/gg/G// on an empty command line), F1 / key bar / menu hints generated from it, legacy-terminal chord warnings |
| P3/P4 review | done | 630 workspace, 5 ignored | adversarial agent fixed 15 bugs (8 high): undo of rename chains/swaps, multi-rename not journaled, sync overwriting files that appeared after compare, checksum verify following ../ and absolute paths, recursive attrs symlink-swap race, fish/zsh quoting in the user menu, delete descending into tmpfs and bind mounts, and more |
| P5a VFS + archives | done | 682 workspace, 5 ignored | core vfs/ (Location, Backend, zip/tar/compressed/external 7z-bsdtar backends, name hardening, bomb limits), Extract/Pack jobs, archive panels (nested, `..` leaves onto the archive), F3/quick view via temp copies, F5 extract, Shift+F1 add to archive; SFTP not started |
| P5b SFTP | done, needs human security review | 756 workspace, 5 ignored | russh 0.66 (ring backend, no system libs) + russh-sftp 4 on a current-thread tokio runtime thread behind a sync, cancellable, timed API; one pooled connection per account, keepalive, reconnect pinned to the accepted host key; agent → keys (IdentityFile, id_ed25519/ecdsa/rsa, passphrase prompt) → keyboard-interactive → password via a masked dialog (zeroized buffer); known_hosts (plain, hashed, `[host]:port`, `@revoked`), unknown key → fingerprint dialog defaulting to Cancel, changed key refused; `~/.ssh/config` Host/HostName/User/Port/IdentityFile; Location::Sftp, host panels (cached listings, listing on workers, Esc cancels), `sftp://` command line / `cd sftp://`, `connect` (Shift+F12), upload/download/mkdir/rename/delete as jobs (temp name + no-replace rename), refusals; in-process test server crate `testkit`; release binary 12.5 MB (+4.2 MB) |
| P6 previews + git | done | 714 workspace, 5 ignored | syntect highlighting with bounded checkpoints (viewer F5), ratatui-image quick view (kitty/iTerm2/sixel/half blocks) with decode limits, git status column + branch via `git status --porcelain=v2 -z` (3 s timeout, repo-local filter commands blanked); release binary 8.3 MB |
| P7 platform + release | done (rc.1) | 741 workspace, 5 ignored (release mode too) | clippy clean for Windows gnu/msvc, macOS x86_64/aarch64, Linux musl; Alt+F1/F2 drive menu (drive letters / mountinfo / /Volumes); hidden+system attrs, UF_HIDDEN, NSFileManager trash, ShellExecuteW open, verbatim-path simplification, case-folded compare on Windows/macOS; 1.0.0-rc.1 with git commit in --version; generated man page + bash/zsh/fish completions; cargo-deb metadata, brew/scoop/winget templates, release workflow (musl static, macOS universal, Windows static CRT); README/CHANGELOG/CONTRIBUTING. License still undecided |
| P5b+P7 merge | done | 783 workspace, 5 ignored | release binary 12.5 MB (budget 15 MiB); Windows cross-check with SFTP blocked here (ring needs a mingw C compiler), so CI on Windows is the first real check |
| P5–P7 review | done | 801 workspace, 5 ignored | adversarial agent fixed 14 bugs (6 high): git filters via config.worktree and submodules, changed host key offered for trust when known_hosts was unreadable or non-UTF-8, no-clobber remote rename race (now hardlink@openssh.com), zip-slip via link chains, pack following a swapped-in symlink, plus cancel/limit, mountinfo, bash completion and Windows-path fixes |

Both P3/P4 rounds were cut off mid-way by the weekly agent usage limit (Dec 17); every agent had
committed its work, and the leftovers were reviewed, finished and merged by hand on Dec 18.

Known gaps carried forward:
- `[keys]` covers the panels screen only; the viewer, dialogs, overlays (bookmarks, jump box, tree),
  quick search and Alt+letter keep fixed keys. Bare printable keys can't be bound.
- Terminals without the kitty keyboard protocol report Ctrl+M as Enter, so multi-rename is reached
  through F9 → Commands there; same for Ctrl+\ / Ctrl+Enter / Ctrl+[ (fallback keys exist; F1 marks
  such chords with `*`, `--check-config` warns when `[keys]` uses one).
- Strict 1 s panel_scale checks are #[ignore]d (run with `--release -- --ignored`).
- Undo of a move records no dev/ino, so it can move back a different item that took the old name (never overwrites).
- Repeated Ctrl+Z can run dependent undo jobs at once; steps may fail out of order (never overwrite).
- Verify reads the checksum file itself with a blocking read (a FIFO named *.sha256 would hang the worker).
- Folder-size cache checks only the root folder's mtime.
- SFTP: `~/.ssh/config` Include, Match, ProxyJump/ProxyCommand, HostKeyAlias and the rest are
  ignored (recorded as unsupported); `@cert-authority` lines and host certificates are not used;
  agent auth is Unix-only and untested (no in-process agent). Any known key for a host that does not
  match counts as a changed key (stricter than OpenSSH, which also accepts another known key type).
- SFTP: russh keeps its own copy of a typed password (not zeroized); a decrypted key stays in memory
  for reconnects; reconnecting after password auth asks again. No-replace rename checks then renames
  (race window; relies on the server refusing to rename over a file, as OpenSSH's does); replacing
  without posix-rename is remove + rename. A connection dying during cancel cleanup can leave a
  `.farm-part-*` file. Names that are not valid paths for farm (e.g. containing `\`) are hidden.
  `sftp://` addresses are not percent-decoded. Archives on a host are not opened (download first);
  no find, compare, edit, attributes, links, moves across hosts; in a host panel `cd /path` means the
  remote path (`cd`, `cd ~`, bookmarks and history leave).
- `write_atomic` doesn't fsync the directory and replaces a symlinked state file instead of writing through it.
- Image protocols are detected from environment variables only; kitty/iTerm2/sixel drawing untested in real terminals.
- Archives: 7z/rar spawn one process per read; an archive changed on disk is not re-read; limits not configurable.
- Delete refuses folders containing mount points; off Linux, a btrfs subvolume may be treated as one.
- Panelize and temp-panel refresh stat files on the UI thread.
- Two farm instances: the last to save bookmarks/frecency wins.
- P7: never run on real Windows or macOS (only cross-target clippy and CI config); drive menu shows no
  volume labels or free space; Windows attributes beyond read-only/hidden/system are not shown or
  editable; `%` in file names is still expanded by cmd.exe in user-menu/association commands; Windows
  trash cannot be undone; packaging templates and the release workflow are untested until a tag is pushed.
- SFTP: a directory listing is held whole in memory (bounded only by the op timeout); remote paths
  can be redirected by server-side symlinks in intermediate components (SFTP has no openat);
  replace without posix-rename is remove + rename; russh keeps a non-zeroized copy of passwords and
  keyboard-interactive answers; known_hosts append is read-modify-write (concurrent appends can be lost).
- Windows: alternate data stream names (`a:b`) in downloads/extracts untested; SFTP not cross-checked
  here (ring needs a mingw compiler), so Windows CI is the first real build.
- 1.0 needs the owner: license, real Windows/macOS testing, code signing, packaging URLs/hashes, publishing.
- Windows (found by CI, tests ignored there until looked at on a real machine): archive extraction jobs ask
  questions instead of finishing (`vfs_jobs.rs`), `rename_entry` race test, watcher re-arm after the watched
  folder is deleted, bookmark backup of invalid entries, 7z listing layout, bash completion tests.
- macOS: relative hard-link creation (`tools_ops.rs`) lands in the wrong folder.
