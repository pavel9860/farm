# farm code audit

Per-file tables at the end cover every source and test file by script (heuristic metrics, not a manual read). Only findings I verified in the source are listed, with file references. The requested counts (50 per category) are **not** met: the code base is ~44.6k lines of source and ~21.6k of tests in 106 test files, and padding to those counts would mean inventing items. Each section shows the real count. Items marked *(unverified)* are suspicions I did not confirm.

## 1. Architecture problems (10)
1. `App` is a god struct: ~35 fields, ~30 submodules adding `impl App` blocks (`tui/src/app/mod.rs:127`). Every feature reaches every field.
2. Screen state is split across `Screen`, `dialog`, `prompts`, `tool`, `overlay`, `quick_view`, `doc_job`. Which one owns a key press is decided by call order in `handle_event`.
3. Editor, viewer, image, find, help and jobs screens each re-implement key handling as a free `match` (`editor_key`, `viewer_key`, `find_key`, `image_key`, `help_key`, `jobs_key`). There is no shared `Screen` trait.
4. Key bindings are declared in four places: `ACTIONS` names, `tui/src/keymap.rs`, help rows, `core/src/config/defaults.rs`. The editor keys bypass the keymap entirely (hard-coded `ctrl_char(&key, 's')`, `tui/src/app/editor.rs:220`), so they cannot be rebound.
5. The editor clipboard is an internal `String` on `App` (`clipboard`), not the system clipboard, and it is not shared with the viewer or command line.
6. Document extraction (`DocJob`), find, dir sizes, git, SFTP each have their own ad-hoc thread plus channel plus poll-on-tick pattern; there is no common background-task abstraction.
7. `core/src/viewer` (file-offset streaming) and `core/src/textedit` (in-memory lines) are two separate text models; syntax highlighting needed a second implementation (`textedit_syntax.rs`) on top of shared internals exported `pub(crate)`.
8. `tui/src/app/mod.rs` is both the module index and the state definition, with `pub` re-exports mixed with private `mod`s.
9. `core` exposes both `panel.rs` and `panel/` style submodules (`panel/archive.rs`, `panel/remote.rs`): the panel type knows about archives and SFTP, so the "navigation model" is not backend-neutral despite the `vfs` layer.
10. Windows/macOS behaviour (case folding, verbatim paths, ShellExecute) is gated by `cfg` inside shared modules rather than behind a platform trait, so it can only be tested on that OS (only CI sees it).

## 2. Smells (12)
1. `edit_cursor` fetches the cursor entry, tries the built-in editor, then re-fetches for the external path.
2. `Option<Option<Picker>>` for the image picker (`mod.rs`, `picker`): the double option encodes "not yet probed" vs "none available".
3. `editor_key` is a ~120-line `match` with 20+ guard arms (`KeyCode::Char(_) if ctrl_char(...)`).
4. `ViewerScreen.notice`, `EditorScreen.notice`, `App.message` are three separate transient-message mechanisms.
5. `#![allow(deprecated)]` at module level in five core files and several test files for `filetime`; it hides any other deprecation in those modules.
6. `#[allow(clippy::too_many_arguments)]` in `tui/src/syntax_style.rs:37`.
7. `Cell` (`app/editor.rs`) lives in `app` but is a rendering concept used by `ui/editor.rs`; `visible_text` exists only for tests.
8. The per-file scan below found non-test `unwrap`/`expect` only in `testkit/src/lib.rs` (14, dev-only), and `testkit/src/fs.rs` (2); `placeholders.rs` hits are in its test module. The earlier "129" counted test code, so the CLAUDE.md rule holds for shipped code.
9. Magic numbers: `CHECKPOINT_ROWS` 128, `MAX_BYTES` 256 MiB, doc limits, `TAB` 4 are not configurable.
10. `adv_`, `p4_`, `p6_`, `rev`, `pnl00x`, `cfg00x` prefixes in test names are phase-history labels, not subjects.
11. `Screen::Image` and `ImageScreen` duplicate part of what `QuickView` already does for images.
12. Boolean flags on `App` (`hide_inactive`, `fullscreen`, `serial`, `dirty`) form implicit modes.

## 3. Unnecessary machinery (5)
1. `Option<Option<Picker>>` caching for something probed once.
2. `EditorHighlighter` checkpoints every 128 rows plus per-scope role `HashMap`: sound, but used only for files the editor opens; plain re-parse from the nearest checkpoint on each frame is repeated work anyway (see §8).
3. `DocCache` temp directory for extracted text that could be kept in memory (capped at 4 MiB per doc).
4. Separate `Effect::Edit` round trip for `$EDITOR` rename in `tui/src/app/tools/editor.rs`, now that a built-in editor exists.
5. Two temp-file creators: `tools/editor.rs::temp_file` and `DocCache`.

## 4. Stale architectural decisions (4)
1. Keybar was removed but `layout.rs` still carries the rows concept, and `help`/docs still describe `1Help 2Menu`-style bars in spec text *(grep before trusting)*.
2. `$EDITOR` is still the path for bulk rename even though the editor is built in.
3. The spec test table in `spec/tool-specification-v0.1.md` §6 was rewritten by hand and will drift again.
4. Viewer `SyntaxRole` plumbing is `pub(crate)`-exported for the editor, a workaround for the earlier decision to make the viewer own highlighting.

## 5. Back-and-forth operations (6)
1. `TextBuffer::from_bytes` -> `decode_bytes` -> `from_text`: bytes are copied, decoded to `String`, then split into `Vec<String>` (`core/src/textedit.rs:96-130`).
2. `save` -> `to_text` joins all lines into one `String`, then `to_bytes` re-encodes it, then `write_atomic` writes it: three full copies.
3. `trim_trailing_whitespace` and `replace_all` each build the whole text, transform it, and re-split.
4. `find_next` folds each line to `Vec<char>` per call (`textedit.rs:538`).
5. Doc extraction: file -> zip part -> XML `String` -> text `String` -> cache file -> viewer reads cache file again.
6. `edit_cursor`: entry looked up twice (see §2).

## 6. Repetitions (7)
1. Esc/F10 -> `Screen::Panels` in six key handlers.
2. Up/Down/Page clamping repeated in help, jobs, find, image handlers.
3. Atomic temp-file creation with `create_new` loops (`tools/editor.rs`, `state.rs`, `docs.rs`).
4. 79 test files each build their own tempdir/setup helper rather than using `tui/tests/common` or `core/tests/*_common`.
5. `fs::read_to_string(...).ok()` config-ish readers in `sftp/auth.rs`, `sftp/connect.rs`, `known_hosts.rs`.
6. Confirm-dialog construction literal repeated (`ConfirmKind::EditorDiscard` and others) instead of a builder.
7. `copy`/`cut` in `app/editor.rs` duplicate logic that `TextBuffer::cut` already has.

## 7. Compactable (4)
1. `editor_key` movement arm: nested second `match key.code` repeats the outer one.
2. Navigation handlers can share one `scroll_key(page, len)` helper.
3. `ci_config.rs` four tests can be one table-driven test.
4. Modules above the 500-line cap are close: `textedit.rs` 650 (over), `vfs/mod.rs` 637 (over), `app/mod.rs` 575 (over), `sftp/backend.rs` 557, `dialog.rs` 548, `extract.rs` 534. CLAUDE.md says <= ~500.

## 8. Inefficient methods (6)
1. `TextBuffer::from_bytes`/`open` read the whole file (`fs::read`) and the 256 MiB cap means worst case about 3x that in memory at once (bytes + String + lines).
2. `replace_all`/`trim_trailing_whitespace` O(n) full-text rebuild; undo stores the whole prior text as one entry.
3. `find_next` allocates per line.
4. `EditorHighlighter::rows` clones parse state and re-parses up to 128 rows on every frame, with no cache of the visible window.
5. `Vec<String>` per-line storage: every insert in a long line is O(line); acceptable, but a gap/rope buffer would be better for 100 MB files.
6. `cells()` allocates a `String` per cell for each visible row each frame.

## 9. Slow implementations (3)
1. Editor frame cost grows with syntax checkpoint distance (see §8).
2. Doc extraction for large PDFs is single-threaded and blocks only the worker, but the result is capped at 4 MiB after full extraction, so the work is done for nothing on huge docs.
3. Debug test build time: every `core` change recompiles about 100 integration test binaries (2 to 9 minutes per full run), the main developer-speed problem.

## 10. OOP / modelling violations (4)
1. `App` exposes behaviour by `pub(super)` methods across modules, so there is no encapsulation boundary between features.
2. `Screen` is an enum switched on in many places instead of a trait with `key`, `render`, `tick`.
3. `EditorScreen` fields (`buf`, `top`, `search`, `replace`) are public to `ui/editor.rs`, which mutates `top`/`left` while drawing (`follow_cursor`).
4. `render(&mut App)` mutates state (scroll bookkeeping, `take_dirty_from`), so drawing is not pure.

## 11. Best-practice violations (4)
1. Modules over the stated 500-line cap (see §7).
2. (Withdrawn: no `unwrap` in shipped code; only dev-only `testkit`.)
3. Doc-sync via `FARM_UPDATE_DOCS=1` tests that rewrite files: a test with a side effect.
4. Workflow tests assert on YAML text instead of running a linter such as `actionlint`.

## 12. Unnecessary connections (3)
1. `core::textedit_syntax` depends on viewer internals (`viewer::{detect_grammar, syntax_set, role_for_scope, ...}`).
2. `ui/editor.rs` depends on `app::cells` and `core::textedit_syntax::role_at`.
3. `core::docs` depends on `zip` and `pdf-extract` in the same crate as file jobs; document extraction could be a feature or separate crate to keep the 15 MiB gate easy.

## 13. Stale tests (4)
1. `tui/tests/adv_placeholders.rs`: fine in itself, but named by phase.
2. Tests named by requirement id (`pnl00x`, `cfg00x`, `arc001`, `srch001`) whose spec ids no longer map to the rewritten §6 table.
3. `core/tests/adv_viewer.rs:430` has a bare `#[ignore]` with no reason.
4. `core/tests/*.proptest-regressions` files kept for tests that may have been renamed *(unverified)*.

## 14. Slow tests (observed earlier in this session)
1. `core/tests/watch_dirwatcher.rs` about 4.5 s (11 `sleep`s).
2. `core/tests/adv_watch.rs` about 2 s.
3. `tui/tests/pty_smoke.rs` about 2 s (real binary and PTY).
4. `core/tests/sftp_connect.rs` about 1.6 s.
5. `core/tests/adv_archive_jobs.rs` about 1.2 s.
6. `tui/tests/p6_previews.rs`: 5 `sleep` calls.
7. `core/tests/panel_scale.rs`: three wall-clock budgets, `#[ignore]`d, so they never run in CI.

## 15. Unorganized tests (6)
1. Names mix phase (`p4_`, `p6_`, `adv_`), requirement id (`pnl008_`, `cfg001_`) and subject (`jobs_copy`).
2. `adv_*` files live apart from the module tests they probe (`adv_jobs` vs `jobs_*`).
3. `core/tests/jobs_common` and `vfs_common` helper dirs next to `tui/tests/common`: three setups.
4. Helper functions like `press`/`key` redefined per test file.
5. Largest files (`jobs_copy` 691, `adv_jobs` 615, `p6_previews` 549) mix several subjects.
6. Test count is 861 but there is no per-area index outside the hand-written spec table.

## 16. Always-positive or weak tests (4)
1. `tui/tests/ci_config.rs`: the pinned-action check only asserts the line contains `@`, which any action reference satisfies.
2. `ci_config.rs`: `contains(...)` checks pass if the string appears in a comment.
3. Doc-sync tests pass trivially when run with `FARM_UPDATE_DOCS=1` (they rewrite the expected file first).
4. About 45 `let _ =`/`is_ok()` style assertions across tests only prove "does not error", not the result *(count from grep, not each reviewed)*.

## 17. Unimportant tests (2)
1. `tui/tests/ci_config.rs::committed_lockfile_covers_every_workspace_crate` duplicates what `--locked` already enforces.
2. `tui/tests/ci_config.rs::toolchain_and_size_budget_agree_across_files` checks literal strings in two YAML files.

## 18. Important parts without tests
1. Editor mouse handling (clicking, wheel, selection) in the built-in editor.
2. Editor reacting to the file changing on disk while open.
3. Editor on a ~256 MiB file (memory, time); no performance test.
4. Highlighting cost on huge or long-line files in the editor.
5. Real terminal image protocols (Kitty, iTerm2, Sixel); only the fallback path is exercised.
6. Windows and macOS code paths: verified only by CI, which has not been observed passing.
7. SFTP agent authentication and passphrase prompts.
8. Quick view on a failing document extraction (corrupt zip, encrypted PDF).
9. Image screen with unreadable or oversize images in a mixed directory.
10. Editor clipboard across screens (copy in editor, paste in command line).
11. Binary size gate after adding `pdf-extract` and `encoding_rs`: never measured locally.
12. Terminal resize while the editor, image or document screens are open.

## Suggested order
1. Run and read the first CI result on macOS and Windows.
2. Split `textedit.rs`, `vfs/mod.rs`, `app/mod.rs` below 500 lines.
3. Introduce a `Screen` trait and a shared scroll-key helper to remove §6 duplication.
4. Move editor keys into the keymap so they are rebindable.
5. Rename tests by subject and share one tempdir/key helper.
6. Replace `ci_config.rs` text checks with `actionlint`.

Per-file findings: see [AUDIT_FILES.md](AUDIT_FILES.md).
