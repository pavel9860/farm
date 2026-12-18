# farm: user-needs research for TUI file managers (Dec 2026)

Scope: Far Manager / far2l, Midnight Commander (mc), Total Commander (TC), Double Commander (DC), yazi, nnn, lf, ranger, broot, xplr, superfile, vifm.
Method: official docs/READMEs, GitHub issue search sorted by 👍 and by comment count (pulled via the GitHub search API on 2026-12-16), maintainer forum posts, and a few HN/Reddit/Lemmy/Habr threads.
Confidence tags: **[high]** = primary source read directly; **[med]** = secondary source or a single thread; **[low]** = inference or unverified.
Caveat: GitHub 👍 counts on file-manager repos are small (mostly under 60), so they show relative pull, not absolute demand. Several pages were read from cached copies (the fetch tool notes the retrieval date where known).

## Summary (10 lines)
1. The most common complaint, across tools of every age, is a UI that blocks during listing, preview or copy on large or slow (network) directories: ranger #1173, Far #513, lf #435, vifm #481, superfile #563. yazi's main pitch is fixing this with async I/O and cancellable tasks. [high]
2. Background copy is long established in orthodox FMs: TC has a Background Transfer Manager with a queue (F5 then F2), and mc has a "Background" button plus a Background Jobs screen. A *serial queue* is the recurring gap (mc #2240, open since 2010). [high]
3. Far's panel toggles are confirmed in the official help: Ctrl+P "Hide/show inactive panel", Ctrl+O "Hide/show both panels", Ctrl+Alt+Shift temporarily hides both. [high]
4. Orthodox features that users praise: Ctrl+O shell toggle, find→panelize/temp panel, select-by-mask, dir compare/sync, F3/F4, archives-as-folders, TC multi-rename (preview + undo). [med–high]
5. An integrated subshell is valued, but it is fragile: mc #4625 (126 comments) and #4789 (75 comments) are subshell-startup hangs. [high]
6. Reasons people switch to yazi: speed, image preview out of the box, zoxide/fzf, a plugin manager, the cd-on-exit `y` wrapper, git status, trash, tasks with progress and cancel. [med–high]
7. Network filesystems are a weak spot even for yazi: inotify-style watching misses NFS changes (#2500), and a per-file MIME probe stalls on rclone mounts. [high]
8. lf (built-in editor/pager, tabs) and nnn ("feature-bloat is the last thing") list features they deliberately leave out. A Habr commenter says the same of far2l: "no need to cram it all into a file manager". [high]
9. Graphics protocols have converged on kitty and iTerm2 (inline images), with Sixel as a fallback. Windows Terminal has had Sixel since 1.22; Ghostty has no plans for Sixel; Alacritty rejects image protocols. [med–high]
10. New Far-lineage entrants in 2025–26 (f4 in Go, Rat Commander, Oxide in Rust/ratatui) show demand. f4 is fully AI-generated and its binary is about 110 MB, a warning against chasing feature parity. [med]

---

## 1. Top recurring complaints per tool

### Blocking UI, slow big directories, progress, cancel
- **ranger:** in folders of about 100k files the UI hangs. A maintainer explains: "Ranger lists all the directories you might highlight and stats all the files in them". The work runs on the main thread and cannot be interrupted. A core member adds: "proper multithreading is a difficult problem and a constant maintenance burden." https://github.com/ranger/ranger/issues/1173 (13 👍, 21 comments, open) [high]
- **ranger:** "Show copy speed in status line" is the 3rd most-👍 issue (35 👍, open). https://github.com/ranger/ranger/issues/738 [high]
- **lf:** a user asks for any indicator of long-running delete/move, because 60 GB deletes take 3–4 minutes with nothing shown, so the user may act on the item again. https://github.com/gokcehan/lf/issues/435 (10 👍, open) [high]
- **vifm:** its top open feature request is "[FR] decouple UI thread from file preview". https://github.com/vifm/vifm/issues/481 (15 👍) [high]
- **superfile:** "Would it be possible to make preview async from scrolling?" https://github.com/yorukot/superfile/issues/563 (27 comments) [high]
- **Far Manager:** "Make Far multithreaded" (open). Ctrl+Q and directory scans are "not as fast as they could be" on SSDs. https://github.com/FarGroup/FarManager/issues/513 [high]
- **Total Commander:** parallel background copies to the same disk compete. One user reports "two transfers in parallel run at less than 10% of the speed" and asks for a "queue to background" button. https://ghisler.ch/board/viewtopic.php?p=439972 [med]
- **mc:** "Background jobs queue (aka: file copy queue)", open since 2010, 22 comments. The ask is to run jobs on slow devices "one at a time" with a max-concurrency setting. https://github.com/MidnightCommander/mc/issues/2240 [high]
- **Double Commander:** "Deleting is extremely slow" (open, 19 comments). https://github.com/doublecmd/doublecmd/issues/812 (title only read) [med]

### Network filesystems
- **yazi:** changes on an NFS server don't appear on the client. A participant notes "NFSv4 does not emit change notifications on remote changes". After fixes, a manual refresh works but "Yazi does not auto-reload". https://github.com/sxyazi/yazi/issues/2500 (36 comments) [high]
- **yazi:** freezes of up to a minute on big rclone/Google Drive mounts, caused by a MIME check on every file. Ranger blocks entirely on slow sshfs. (r/commandline "Is yazi overhyped?", Mar 2025) https://redlib.hyperreal.coffee/r/commandline/comments/1jcej42/is_yazi_overhyped/ [med]
- **mc:** "shell link via ssh fails to restore after connection lost" (2010, open, 12 comments). https://github.com/MidnightCommander/mc/issues/2256 [high]
- **far2l:** NetRocks is its most-discussed plugin area: "rclone support in netrocks" has 52 comments, and there are requests for an rclone protocol broker and for Docker filesystems. https://github.com/elfmz/far2l/issues/1816, /1861, /1500 [high]

### Integrated shell and terminal fragility
- **mc 4.8.32:** slow start on macOS, with 126 comments, the most-discussed issue in the repo. The subshell handshake escape sequence is sent before zsh's ZLE is ready, so mc waits for a timeout. Workarounds are bash or `mc -u` (no subshell). https://github.com/MidnightCommander/mc/issues/4625 [high]
- **mc:** "Slow (10s) startup when shell startup file flushes TTY" (75 comments). fastfetch in fish/bashrc breaks it. A maintainer proposes limiting rc hooks to shells with clean hooks, "which are `bash` and `fish`". https://github.com/MidnightCommander/mc/issues/4789 [high]
- **mc:** Ghostty Shift+Fn key problems (#5056), and Home/End/Shift+Fn problems under screen/tmux (#2978). Function-key and modifier handling across terminals is a constant source of bugs. [high]
- **far2l:** it grabs exclusive hotkeys, which breaks Alt+Tab on Mint. The maintainer expects Wayland to break the workarounds. https://habr.com/en/articles/903796/comments (Apr 2025) [med]
- **mc on HN (2025):** Esc-key delay, unintuitive shortcuts, and a .rc file to carry across systems. https://brianlovin.com/hn/45271481 [med]

### Unicode
- **yazi #108:** nothing displayed after fzf jump into a folder with a Chinese name (32 comments). **nnn #1692:** duplicate letters with emoji/nerd-font icons. **mc #4507:** shell link shows wrong Cyrillic/diacritic names. **far2l #1000:** localized date format. All found via the GitHub issue search. [high: the issues exist; low: how widespread]

### Config, packaging, churn
- **yazi:** "Migrating to Yazi v0.4.0" (24 👍) and plugin-pack errors (#2600, 25 comments) show breaking config changes as a pain point. [med]
- **lf:** "unknown option: colors" (15 👍), a breaking option change. https://github.com/gokcehan/lf/issues/879 [high]
- **mc:** "Package-friendly configuration system (.d support)" metaticket, open since 2009. https://github.com/MidnightCommander/mc/issues/1677 [high]
- **ranger:** "Any plan to release next version?" is its #1 issue (44 👍): a stalled project. https://github.com/ranger/ranger/issues/2702 [high]

### Other top requests (by 👍)
- **yazi:** the "Feature requests" mega-thread (62 👍, 234 comments), remote file management (56 👍), nucleo/built-in fuzzy finder (25), configurable preview location (15), enhanced fzf (14), DnD (12), nnn-style repeated filtering (11), glob-based hiding (10). [high]
- **superfile:** "Mouse Mode" is #1 by a wide margin (43 👍), followed by file preview (16) and "(S)FTP in a panel" (9). https://github.com/yorukot/superfile/issues/125 [high]
- **broot:** vim mode (56 + 45 👍 across two issues), multi-file selection (26), nerd-font icons (21). [high]
- **Far Manager:** "Support multiple platforms" (25 👍, the top issue by far). https://github.com/FarGroup/FarManager/issues/3 [high]
- **mc:** "delete to trash" (open since 2013, 5 👍). https://github.com/MidnightCommander/mc/issues/3072 [high]
- **far2l:** tabs (#840), a RESearch port (#1541), Colorer in the viewer (#1234). [high]

## 2. Features used and loved in orthodox FMs
- **Ctrl+O shell toggle and command line.** HN: "if you press Ctrl+O in MC it will switch to a normal shell command prompt". Ctrl+X Ctrl+T puts tagged files on the command line. https://brianlovin.com/hn/45271481 [med]
- **Find → panelize / temporary panel.** HN: "Recursively find files -> Panelize alone is worth the price of admission". Far: Alt+F7 results go to the Temporary Panel. https://brianlovin.com/hn/45271481 and https://lifehacker.ru/15-poleznyx-funkcij-far-manager/ (2013) [med]
- **Select by mask ("+"), folder history, folder compare, Quick View.** Debian ftp-masters reportedly use mc's Quick View and Lynx-like mode to review source trees. Same HN thread. [med]
- **Far's useful-features list:** Ctrl+1..5 view modes, Ctrl+F3..F12 sort, temp panel, Ctrl+I filter by type, process list, Alt+F12 folder history, Advanced Compare, macro recording, encoding switch in the editor (Shift+F8). https://lifehacker.ru/15-poleznyx-funkcij-far-manager/ [med; old source]
- **TC multi-rename (Ctrl+M):** placeholders `[N] [E] [C] [d]`, regex search/replace, live before/after preview ("not actually renamed until the Start! button is pressed"), undo that works even after the tool is closed, plugin fields, saved presets, chained steps. https://ghisler.ch/wiki/index.php/Multi-rename_tool [high for capabilities; med for "most loved"]
- **TC:** synchronize dirs (including subdirs and ZIP), compare by content, Lister, archives as subdirectories, packer plugins, command line, button bar. https://www.ghisler.com/featurel.htm [high]
- **far2l on Linux (Habr, Apr 2025):** "самая полезная программа в линуксе" ("the most useful program on Linux"). The system clipboard (OSC 52) is named its main advantage. One user misses "synchronize panel". https://habr.com/en/articles/903796/comments [med]
- **far2l NetRocks** covers SFTP, SCP, SHELL, FTP, FTPS, SMB, NFS, WebDAV and S3. Other bundled plugins: multiarc, colorer, tmppanel, ADB/MTP, Python. https://github.com/elfmz/far2l [high]
- **Archives as folders** are requested in modern FMs too: ranger #456 "Explore archives like a normal folder" (20 👍, open) and broot #197 (9 👍). [high]
- **User menu (F2):** mc "Modernize user menu" (#4571, 40 comments) shows it is still in active use. [med]

## 3. Why users switch to modern TUI FMs (yazi especially)
- **yazi README:** "All I/O is asynchronous"; async task scheduling "with real-time progress, cancellation, and internal priorities"; image protocols (kitty, iTerm2, Sixel, Ghostty, Windows Terminal ≥1.22, WezTerm, foot, Konsole…, plus Überzug++ and Chafa fallbacks); concurrent Lua plugins (previewers, preloaders, fetchers); package manager; ripgrep/fd/fzf/zoxide; bulk rename; trash; git integration; mount manager; DDS cross-instance pub-sub; about 42k ⭐. https://github.com/sxyazi/yazi [high]
- **r/archlinux "best terminal file manager" (2025, 121 comments):** yazi is the top recommendation, "Yazi's the new standard as it just works out of the box and is dramatically faster". Ranger is called "slow AF". mc is praised for its two-pane layout and speed but lacks image preview. https://axebps-redlib.hf.space/r/archlinux/comments/1jhi8wt/what_is_the_best_terminal_file_manager [med]
- **Lemmy (yazi 25.12.29 release):** it "integrates well with fzf and zoxide". https://lemmy.world/post/40967601 [med]
- **cd-on-exit:** yazi's documented `y` wrapper uses `--cwd-file` (q quits and changes directory, Q quits without). nnn lists "Change directory at exit", and lf #245 (9 👍) asked for the same. Every modern FM ships this. https://yazi-rs.github.io/docs/quick-start [high]
- **Bulk rename via $EDITOR:** nnn uses vidir and yazi has built-in bulk rename. Ranger's bulkrename breaking from a libcurses change was a 29 👍 issue (#2934), which shows heavy use. [high]
- **Git status:** git.yazi is an official plugin. [high]
- **Trash:** a yazi feature. Ranger #1798 "crashes when deleting to Trash" (20 👍); mc trash request open since 2013. yazi #175 "trash feature optional?" (28 comments) shows some users want permanent delete as the default. [high]
- **Undo:** the vifm user in the "overhyped" thread names undo as the feature missing elsewhere. superfile #322 asks for undo/redo. [med]
- **Mouse:** superfile's #1 request; yazi supports mouse and DnD. [high]
- **Remote:** yazi shipped VFS with a built-in `sftp` scheme (`yazi sftp://my-server`, ssh-agent auth) around v25.12.29. https://yazi-rs.github.io/docs/configuration/vfs and https://lemmy.world/post/40967601 [high that it exists; med for the version]

## 4. Rarely used or "bloat" features
- **lf non-features:** "Tabs or windows (better handled by window manager or terminal multiplexer)", "Builtin pager/editor (better handled by your pager/editor of choice)", and builtin file-op commands. https://github.com/gokcehan/lf [high]
- **nnn:** "A feature-bloat is the last thing in my mind." https://github.com/jarun/nnn [high; the cached README copy may be old]
- **far2l critic (Habr):** "Линукс умеет, необязательно было это всё пихать в файловый менеджер" ("Linux can do it; there was no need to cram it all into a file manager"). https://habr.com/en/articles/903796/comments [med]
- **Counter-evidence:** a built-in viewer/editor is still valued by orthodox users (F3/F4 on HN). mc's oldest open requests include syntax highlighting in the viewer (#28), and far2l has Colorer-in-viewer (#1234). Keep a fast viewer; make the editor an `$EDITOR` handoff with optional built-in. [med]
- **FTP clients vs sshfs/rclone:** yazi's maintainers built remote support on OpenDAL and consider protocols outside it obsolete. Users proposed simply using rclone. https://github.com/sxyazi/yazi/issues/611. far2l users ask for rclone via NetRocks. Plain FTP demand is low (mc FTPS #3343 has 2 👍); SFTP is the protocol that matters. [med]
- **Duplicate finders, process explorers, disk managers, PDF/.NET viewers:** these appear in new entrants (Rat Commander, f4) but no issue-tracker demand turned up for them in the trackers I searched. [low]
- **Macro recorders:** listed in Far's "useful features" (2013). far2l has an open "Macro engines as separate backends" (#1409, 3 👍). Little modern demand found. [low]
- **Built-in media/PDF viewers:** users want *previews* (yazi, superfile #26), not full viewers. Preview through external tools (bat, chafa, pdftoppm) is the norm. [med]

## 5. Concrete facts
- **Far Ctrl+P / Ctrl+O:** yes. The official help says "Hide/show inactive panel #Ctrl+P#", "Hide/show both panels #Ctrl+O#", "Temporarily hide both panels #Ctrl+Alt+Shift# (as long as these keys are held down)". Also Ctrl+F1/Ctrl+F2 (left/right), Ctrl+U swap, Ctrl+Q quick view, Ctrl+L info, Ctrl+T tree. https://raw.githubusercontent.com/FarGroup/FarManager/master/far/FarEng.hlf.m4 [high]
- **TC background queue:** yes. Pressing F2 in the F5/F6 copy dialog sends the job to the Background Transfer Manager. Christian Ghisler: "F5 - F2", used "multiple times" to queue. `AlwaysCopyInBackground=2` in wincmd.ini routes all copies there; `cm_OpenTransferManager` opens it. https://ghisler.ch/board/viewtopic.php?p=352431, https://ghisler.ch/board/viewtopic.php?p=439972 [high]
- **mc background copy:** yes. "it is possible to do the copy in the background by clicking on the background button" (Alt-b). Background Jobs screen: "only copy and move files operations can be done in the background"; you can "stop, restart and kill" jobs. Implemented as separate background processes; there is no queue (#2240). https://manpages.debian.org/unstable/mc-data/mc.1.en.html [high; "separate process" = med]
- **Far local copy:** blocking/modal as far as I could verify. #513 asks for multithreading, and #774 asks to keep the copy dialog open. far2l: its 2024 changelog adds backgrounding of *terminal commands* (Ctrl+Alt+Z, return via F12 Screens), and NetRocks help documents a "background feature" for transfers. No evidence found of background local copy in far2l. https://build.opensuse.org/projects/home:danp/packages/far2l/files/changelog?expand=0 [med]
- **yazi task system:** the `yazi-scheduler` crate (v26.5.6). In v25.2.7 source: two `async_priority_channel` unbounded queues. A **micro** queue carries boxed futures; a **macro** queue carries TaskOps. N micro workers read only micro; M macro workers `select!` on both. Priorities are HIGH (cancel hooks), NORMAL (plugins, fetchers, preloaders, size, process) and LOW (copy, cut, link, delete, trash). Cancel runs a registered hook with `canceled=true` or drops the task from `ongoing`. Progress uses `TaskProg::New/Adv` over an mpsc channel and is polled every 500 ms for UI updates. File copy picks a unique destination name unless forced. Current config exposes `file_workers`, `plugin_workers`, `fetch_workers`, `preload_workers`, `process_workers` and `bizarre_retry`. Blog: Tokio + `spawn_blocking`, chunked loading of huge dirs, preloaders limited to the current page, cancellation via abort or an atomic "ticket", render debouncing, two-pass image pre-scaling. https://docs.rs/yazi-scheduler/25.2.7/src/yazi_scheduler/scheduler.rs.html, https://yazi-rs.github.io/docs/configuration/yazi, https://yazi-rs.github.io/blog/why-is-yazi-fast [high]
- **yazi watching:** yes, through the `notify` crate. It uses `RecommendedWatcher`, or `PollWatcher` (500 ms) on WSL. It ignores access events and batches events with `chunks_timeout(1000, 100ms)`, with no notify-debouncer. There is no special network-FS handling (hence #2500 and the earlier #374 "Deleted files still appear"). Mounts are monitored separately. https://docs.rs/yazi-core/25.2.7/src/yazi_core/manager/watcher.rs.html [high for v25.2.7; newer code may differ]

## 6. Trends for 2025–2026
- **Graphics protocols:** the kitty protocol is adopted by Ghostty, WezTerm and others (LWN, Jul 2026: https://lwn.net/Articles/1080821/). Windows Terminal 1.22 added Sixel (Aug 2024: https://devblogs.microsoft.com/commandline/windows-terminal-preview-1-22-release). Ghostty has no Sixel plans, Alacritty "reject[s] any image protocols", and the st Sixel patch was retired in favour of kitty (HN "State of Terminal Emulators 2025": https://brianlovin.com/hn/45799478). tmux passthrough remains a pain point: superfile #1169 (Dec 2025), ranger #539. Implication: support kitty + iTerm2 + Sixel, with a text fallback. [med–high]
- **Keyboard protocols:** far2l ships a kitty keyboard-protocol backend (kitty, Alacritty, Ghostty, foot) and OSC 52 clipboard. This matters for Far-style Ctrl/Alt/Shift+Fn chords. https://github.com/elfmz/far2l [high]
- **Rust TUI stack:** ratatui 0.30.2 (2026-06-19) has split into `ratatui-core` and `ratatui-widgets`, with crossterm, termion, termwiz and termina backends. https://docs.rs/crate/ratatui/latest. New orthodox FMs build on it: Oxide (Rust + ratatui, MC-inspired, https://dev.to/buchslava/oxide-a-new-file-manager-in-the-spirit-of-the-classics-10f8) and Rat Commander (background ops with a "To Background" button, Ctrl+O persistent shell, Ctrl+P command palette, https://raw.githubusercontent.com/dividebysandwich/rat-commander/main/doc/MANUAL.md). [high]
- **Far-lineage revival:** f4 (Go, BSD-3) is a clean-room far2l clone; "Every line of code in this project is AI-generated"; binary about 110 MB; 171 open issues; 266 ⭐. https://github.com/unxed/f4. far2l's GUI build shipped in Ubuntu 25.04 (Habr). [high]
- **AI-agent workflows:** the evidence is thin. Devs use yazi to navigate and review agent-written plans/markdown and lazygit for diffs ("I quickly review it via Yazi or Vim, then let the agent execute"). https://dev.to/jonfir/terminal-as-a-dev-environment-in-the-age-of-agents-f2e. I found no primary evidence of demand for FMs that "watch agent changes". The plausible angle is reliable watching plus git-status/diff-aware panels. [low]
- **Remote as a first-class feature:** yazi VFS/SFTP (Dec 2025), superfile "(S)FTP in a panel", far2l NetRocks/rclone. [high]

---

## Feature value table

| feature | evidence-of-value | sources |
|---|---|---|
| Non-blocking UI (async listing/preview/stat, cancellable) | high | ranger#1173, vifm#481, superfile#563, Far#513, yazi blog |
| Background file ops with progress + cancel | high | mc man page, TC BTM forum, yazi README, lf#435, ranger#738 |
| Serial queue / per-device concurrency limit for copies | med-high | mc#2240, TC forum p=439972, p=352431 |
| Ctrl+O shell toggle / command line + Ctrl+X file insert | high (but fragile) | HN 45271481, mc#4625, mc#4789 |
| Ctrl+P hide inactive panel / Ctrl+O hide both (Far) | med (core Far muscle memory; usage not measured) | FarEng.hlf |
| Quick view panel (Ctrl+Q) / preview pane | high | HN 45271481, yazi README, superfile#26 |
| Image preview (kitty/iTerm2/Sixel + fallback) | high (modern FMs) / low (orthodox users) | r/archlinux thread, ranger#723, lf#134, yazi README |
| Find → panelize / temporary panel | med-high | HN 45271481, lifehacker 2013 |
| Select by mask / filter | high | HN 45271481, lf#128 (20 👍), yazi#2385 |
| Archives as folders | med-high | TC features, ranger#456, broot#197 |
| Multi-rename with preview + undo (TC-style) or $EDITOR bulk rename | high | TC wiki, ranger#2934, nnn README, yazi README |
| Directory compare / sync | med | TC features, HN, Habr (sync panel missed) |
| Built-in viewer (F3) | med | HN, mc#28, far2l#1234 |
| Built-in editor (F4) vs $EDITOR handoff | med for handoff; low-med for full built-in | lf non-features, HN |
| cd-on-exit shell wrapper | high | yazi quick-start, nnn README, lf#245 |
| zoxide / fzf / rg / fd integration | high | yazi README, yazi#140, #2546, Lemmy |
| SFTP/remote panels (vs FTP) | high SFTP / low FTP | yazi#611 + VFS docs, superfile#134, far2l#1816, mc#3343 |
| rclone/sshfs friendliness (no per-file probes, manual refresh) | high | r/commandline thread, yazi#2500 |
| Trash support | med-high | mc#3072, ranger#1798, yazi#175 |
| Git status in panel | med | git.yazi official plugin |
| Lua/plugin system + package manager | med-high (yazi), med (far2l plugins) | yazi README, far2l#647, Far#344 |
| Undo for file ops | med | vifm (Reddit), superfile#322 |
| Mouse support | med (superfile #1) | superfile#125, #1559 |
| Tabs | med | far2l#840; lf deliberately omits |
| fs watching (inotify/FSEvents) with poll fallback | high (correctness complaints) | yazi watcher.rs, yazi#2500, #374 |
| kitty keyboard protocol + OSC 52 clipboard | med-high | far2l README, mc#5056, Habr |
| Unicode/wide-char correctness | med | yazi#108, nnn#1692, mc#4507 |
| Mouse/DnD to GUI | low-med | yazi#3968 |
| Duplicate finder, process list, disk manager | low | only in new entrants' feature lists |
| Macro recorder | low | lifehacker 2013, far2l#1409 |
| Built-in FTP client | low | mc#3343; yazi maintainers favour SFTP/OpenDAL |
| Built-in PDF/media viewers (beyond preview) | low | no issue-tracker demand found |
