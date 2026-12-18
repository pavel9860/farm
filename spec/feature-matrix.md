# Feature & Priority Matrix

Grounding: bundled-plugin list and `FCTL_*` panel-control API pulled directly from
`vendor/FarManager/far/plugin.hpp` and `vendor/FarManager/plugins/*` (cloned source,
not memory). Competitive landscape from live web research, cited in chat. far2l
(elfmz/far2l, 2194★, HEAD `bcfe026` 2026-07-12) confirms which of Far's plugin-only
features are load-bearing enough that a "modern" fork already ported them.

Importance: P0 = core identity/must-ship · P1 = expected by power users ·
P2 = differentiator/nice-to-have · P3 = stretch
Complexity: S = days · M = 1–2wk · L = 3–6wk · XL = multi-month / open-ended
Target users: All · PowerUser · SysAdmin · Dev · DataML · Media · Migrator (Far muscle-memory users moving off Windows-only) · AIAgentDev (watching coding-agent file changes live)

## Matrix

| Category | Function | Importance | Complexity | Target users |
|---|---|---|---|---|
| Panel & Nav | Dual-pane orthodox layout | P0 | M | All |
| Panel & Nav | View modes: brief/full/wide/detailed, custom columns | P0 | M | All |
| Panel & Nav | Quick-view preview panel | P1 | M | All |
| Panel & Nav | Tree panel | P1 | S | All |
| Panel & Nav | Tabs per panel | P1 | S | PowerUser, Dev |
| Panel & Nav | Sort modes + custom sort groups | P1 | S | All |
| Panel & Nav | Panel filters (regex/glob) | P1 | S | PowerUser, SysAdmin |
| Panel & Nav | Integrated command line | P0 | S | All |
| Panel & Nav | Bookmarks/favorites menu | P1 | S | All |
| Panel & Nav | Dir/file/command history | P1 | S | All |
| Panel & Nav | Selection model (multi/invert/by-mask) | P0 | S | All |
| File Ops | Copy/Move/Delete/Rename/MkDir | P0 | S | All |
| File Ops | Background async ops queue, live progress | P0 | L | All |
| File Ops | Batch rename (regex) | P1 | M | PowerUser, Dev, Media |
| File Ops | Attributes/permissions/ACL editor | P1 | M | SysAdmin |
| File Ops | Symlink/hardlink handling | P1 | M | SysAdmin, Dev |
| File Ops | Checksum/hash verify | P1 | S | SysAdmin, Migrator |
| File Ops | Recursive dir size (cached) | P1 | M | All |
| File Ops | Duplicate finder | P2 | M | All |
| Viewer (F3) | Text viewer, encoding auto-detect | P0 | M | All |
| Viewer (F3) | Hex viewer/editor | P1 | M | SysAdmin, Dev |
| Viewer (F3) | Syntax-highlighted code preview | P1 | M | Dev |
| Viewer (F3) | In-view search/wrap | P0 | S | All |
| Editor (F4) | Multi-file text editor | P0 | L | All |
| Editor (F4) | Extensible syntax highlighting | P0 | M | Dev |
| Editor (F4) | Column/block select | P1 | M | Dev, PowerUser |
| Editor (F4) | Undo/redo, autosave/recovery | P1 | M | All |
| Archive/VFS | Browse archives as virtual folders | P0 | L | All |
| Archive/VFS | Nested-archive browsing | P1 | M | PowerUser |
| Archive/VFS | Create/modify archive in place | P1 | M | All |
| Network/VFS | SFTP/FTP/FTPS panel | P0 | L | SysAdmin, Dev |
| Network/VFS | SSH passthrough/remote exec | P1 | M | SysAdmin |
| Network/VFS | Cloud object storage panel (S3/GCS/Azure/WebDAV) | P1 | L | SysAdmin, DataML |
| Network/VFS | SMB/NFS panel | P2 | M | SysAdmin |
| Search/Compare | Find file (name/content/regex) | P0 | M | All |
| Search/Compare | Folder compare | P1 | M | Dev, SysAdmin |
| Search/Compare | File diff viewer | P1 | M | Dev |
| Automation | Macro recorder | P1 | M | PowerUser |
| Automation | Scripting language (Lua) | P1 | L | PowerUser, Dev |
| Automation | User command menu | P1 | S | All |
| Automation | File-type associations | P0 | S | All |
| Config/Theme | Multi-theme engine (6 requested styles) | P0 | M | All |
| Config/Theme | Truecolor w/ 256/16-color fallback | P0 | M | All |
| Config/Theme | Per-filetype highlight groups | P1 | S | All |
| Config/Theme | Portable/exportable config | P1 | S | Migrator |
| Plugin System | Native plugin API (stable ABI) | P1 | XL | Dev |
| Plugin System | Scripting-based plugin surface (Lua/Python) | P1 | L | Dev |
| New Viewers | Image viewer (terminal graphics protocol + GUI-native) | P0 | M | Media, DataML, All |
| New Viewers | PDF viewer | P0 | M | All |
| New Viewers | Audio/video viewer (installed codecs only) | P0 | L | Media, All |
| New Viewers | Base document viewer (docx/odt/rtf) | P1 | M | All |
| New Viewers | Embedded lightweight browser pane (OS-native engine only) | P1 | L | All |
| Platform | TUI runs in any real terminal, SSH-safe | P0 | L | All |
| Platform | Standalone GUI shell, same core | P1 | L | All |
| Platform | Cross-platform single codebase (Win/Linux/macOS) | P0 | XL | All |
| Platform | Installed size budget ≤100MB | P1 | M | All |
| Platform | Graceful degrade when optional engine/codec absent | P0 | M | All |
| 2026 Revision | Non-blocking ops as default (fixes named Far complaint) | P0 | L | All |
| 2026 Revision | Git status/diff in-panel | P1 | M | Dev |
| 2026 Revision | Live external-change watch (auto-refresh; agent workflows) | P1 | S | Dev, AIAgentDev |
| 2026 Revision | Vim-mode alternate keybinding layer | P2 | M | PowerUser, Dev |
| 2026 Revision | Accessibility/screen-reader baseline | P2 | L | All |

## Competitive landscape (grounds the "revise for 2026" column above)

**Orthodox dual-pane lineage** (our category): Far Manager (Windows console, plugin-based),
far2l (Linux/macOS port, wx+X11-backed, active — 2194★, pushed 2026-07-12), Midnight
Commander (console, GPL, cross-platform, ranked below Far on keyboard-workflow depth per
community comparison), Total Commander (Windows GUI, paid, huge plugin ecosystem, "dated
interface" is the recurring complaint), Directory Opus (Windows GUI, paid, ranked above
Total Commander for scripting/customization depth), Krusader (KDE GUI), Double Commander
(cross-platform GUI, free/OSS), vifm, WCM Commander, Commander One (macOS).

**Modern TUI wave, 2023–2026** (mostly *not* dual-pane — important): yazi (Rust, async I/O,
35.6k★, terminal-graphics-protocol image preview via an X11/Wayland overlay tool + a
CPU-rendering fallback, Lua plugins, "optional-codec" philosophy — closest architectural
analog to what we're building), ranger (Python, 3-column Miller layout), nnn (C, minimal/fast),
lf (Go, ranger-inspired, lighter), joshuto (Rust, ranger-like), superfile (Go, 2024,
mouse support + multiple visual themes, explicitly chasing GUI-file-explorer polish in a
terminal). Most of this cohort abandoned the two-panel orthodox layout for single-pane/
Miller-column browsing — so keeping Far's dual-pane identity is a real differentiator
against the current trend, not a legacy tax.

## Why these specific 2026 revisions

Two concrete, sourced Far weaknesses drove the "2026 Revision" rows: file operations are
blocking by default (wait-or-Escape-to-cancel, per community comparison), and heavy
reliance on third-party plugins for anything beyond core browsing creates update-to-update
instability — both of which your original spec already routes around by asking for
built-in (not plugin-dependent) viewers. The AI-agent-watch row is not speculative: it's
yazi's own documented current use case (a visible file panel next to a coding agent's
terminal) — a genuinely new class of "target user" that didn't exist in Far's design era.
Cloud object storage (S3/GCS/Azure/WebDAV) alongside classic FTP/SFTP is the other clear
2026-native addition; far2l's own NetRocks plugin already treats S3 as a first-class panel
type, which is a signal the direction is validated, not speculative.
