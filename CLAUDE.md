# CLAUDE.md — working notes for agents

farm: keyboard-first dual-pane terminal file manager (Far Manager lineage), Rust.
Plan and feature decisions: `plan/PLAN.md`. User research: `research/user-needs-2026.md`.

## Layout
- `core/` (`farm_core`): no terminal I/O. jobs/ (background copy/move/delete/trash), fileops,
  panel/ + entry/sort/selection/glob (navigation model), viewer/ (streaming viewer), watch (DirWatcher),
  find, dispatch, command_line, associate, vfs/ (Location, Backend
  trait, read-only archive backends, limits; panels browse archives via panel/archive.rs),
  vfs/sftp/ (russh connection on a runtime thread, auth, known_hosts, ssh config; host panels via
  panel/remote.rs, remote jobs in jobs/upload.rs + jobs/remote.rs).
- `testkit/` (`farm-testkit`, dev-only): in-process SSH/SFTP server on 127.0.0.1 for tests; never
  touch real `~/.ssh` in tests (use `SshSettings::isolated()`).
- core also has drives (Alt+F1/F2 menu entries), platform (case folding, Windows verbatim paths, ShellExecute).
- `tui/` (`farm_tui`, binary `farm`): `App::handle_event(AppEvent) -> Vec<Effect>` state machine
  (app/), rendering (ui/), terminal guard + panic hook (term.rs), event loop (runtime.rs),
  cli.rs (option table), completions.rs and manpage.rs (generate `doc/`; `FARM_UPDATE_DOCS=1 cargo
  test -p farm-tui --test it docs::` rewrites doc/farm.1 and doc/completions after option/key changes).
- `packaging/` templates, `.github/workflows/{ci,release}.yml`. Version lives in `[workspace.package]`.

## Toolchain
rustc 1.97, edition 2024, no MSRV pins. `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` must be green. A PTY exists; `tui/tests/pty_smoke.rs` drives the real binary.
Targets x86_64-pc-windows-{gnu,msvc}, {x86_64,aarch64}-apple-darwin and *-linux-musl are installed:
`cargo clippy --workspace --all-targets --target <t> -- -D warnings` must stay clean (macOS targets need
`CARGO_FEATURE_PURE=1` so blake3's build script skips C). Licensed Apache-2.0: new dependencies must be permissively licensed.
Tests run as root in CI-like sandboxes: chmod-based permission errors don't trigger.

## Rules
- Paths are `Path`/`OsStr` until display; sizes/offsets `u64`; display width via unicode-width; never
  slice strings by byte index for layout.
- No unwrap/expect outside tests. No blocking work on the UI thread (anything that touches disk
  beyond a single metadata call goes through jobs or a worker thread with a cancel flag).
- Never lose user data: temp file + no-replace rename, never follow symlinks on delete, trash by default.
- Modules ≤ ~500 lines. Doc comments on public items; no narrative or changelog comments.
- Tests derive from the behaviour spec in the brief, not from the implementation; each phase also
  gets an adversarial test pass by an agent that didn't write the code.
- Global shortcuts use F-keys/modifiers, never bare printable keys while the command line has focus.
- Far keymap is the default; Ctrl+P hides the inactive panel, Ctrl+O shows the user screen.
- Panels-screen shortcuts go through `tui/src/keymap.rs` (defaults in `core/src/config/defaults.rs`,
  names in `ACTIONS`); a new shortcut needs an action name, a default chord and a help row. Bare
  printable keys only act on an empty command line (gray + - *, the vim preset).
