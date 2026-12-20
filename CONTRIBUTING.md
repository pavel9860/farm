# Contributing to farm

Read `CLAUDE.md` (architecture and rules) and `plan/PLAN.md` (what is built,
what is planned, what was cut and why) before changing anything.

## Toolchain

Rust 1.97 or newer (edition 2024), installed with rustup. No other build
tools are needed; `git` is optional (the build records the commit for
`farm --version`).

```sh
cargo build                     # debug build, binary at target/debug/farm
cargo run -p farm-tui -- DIR    # run it
cargo install --path tui        # install the release build as `farm`
```

## Before every commit

All three must pass; CI runs them on Linux, macOS and Windows:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Cross-platform code is cfg-gated, not guessed at. To check another
platform from Linux, add the target with rustup and run clippy for it:

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
CARGO_FEATURE_PURE=1 cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings
```

(`CARGO_FEATURE_PURE=1` makes blake3's build script skip its C and assembly
code, which a Linux C compiler cannot build for macOS; it only matters for
such checks.)

## Rules that reviews enforce

- No `unwrap`/`expect` outside tests. No blocking work on the UI thread:
  anything beyond a single metadata call goes through the job engine or a
  worker thread with a cancel flag.
- Paths stay `Path`/`OsStr` until they are displayed; display width comes
  from unicode-width; never slice strings by byte index for layout.
- Never lose user data: temp file plus no-replace rename, never follow
  symlinks on delete, trash by default.
- Modules stay under about 500 lines (`tui/src/app/mod.rs` should not grow:
  add a module). Public items get doc comments; no narrative or changelog
  comments in code.
- A new panels-screen shortcut needs an action name in
  `core/src/config/keys.rs` (`ACTIONS`), a default chord in
  `core/src/config/defaults.rs` (`DEFAULT_KEYS`), an `Action` in
  `tui/src/keymap.rs` and a row in `tui/src/app/help.rs`. Global shortcuts
  use F-keys or modifiers, never bare printable keys.
- Tests follow the behaviour described in the plan and the docs, not the
  implementation. Each phase also gets an adversarial test pass by someone
  who did not write the code.

## Generated files

- `README.md` contains the default config file verbatim; when you change
  the config template, paste the output of `farm --print-default-config`
  into it (`tui/tests/it/cli_config.rs` checks).
- `doc/farm.1` and `doc/completions/*` are generated from the option table
  (`tui/src/cli.rs`) and the keymap. After changing options, keys or help
  rows, regenerate them:

  ```sh
  FARM_UPDATE_DOCS=1 cargo test -p farm-tui --test it docs::
  ```

  Without the variable the test fails when the files are out of date.

## Tests

- Unit tests live next to the code; integration tests in `core/tests/` and
  `tui/tests/`. TUI tests drive `App::handle_event` and render into a
  ratatui `TestBackend`; see `tui/tests/common/mod.rs` for helpers.
- Tests run as root in some sandboxes, where chmod-based permission errors do
  not happen; write such tests so they skip rather than fail there.
- Strict performance checks are `#[ignore]`d; run them in release mode:
  `cargo test --release -- --ignored`.

### The PTY smoke test

`tui/tests/pty_smoke.rs` (Unix only) runs the real `farm` binary in a
pseudo-terminal. It uses `tui/tests/support/pty_drive.py`, which forks a
100×30 pty with Python's `pty` module, sets a minimal environment
(`TERM=xterm-256color`, a private `HOME` and data folder), answers the
terminal's capability query, then types: Down, Enter (into `sub/`), F7,
`newdir`, Enter, F10, Enter. The Rust test checks that farm exited with
status 0, that `sub/newdir` exists, that `--cwd-file` received `sub`, that
the transcript left the alternate screen after the last redraw, and that
nothing panicked. It needs `python3`; without it the test prints
"skipped" and passes. Run it alone with:

```sh
cargo test -p farm-tui --test pty_smoke -- --nocapture
```

## Releases

`.github/workflows/release.yml` builds release archives for a `v*` tag
(the tag must match the crate version) and uploads them as workflow
artifacts; it publishes nothing. Packaging templates are in `packaging/`.
The CI size gate keeps the release binary under 20 MiB.

## License

farm is licensed under the Apache License 2.0 (`LICENSE`). By sending a
contribution you agree it is licensed under the same terms (section 5 of
the license). New dependencies must be permissively licensed (MIT, Apache-2.0,
BSD, ISC, Unlicense, CC0 or similar); no GPL-only or LGPL-only crates.
