# Per-file audit

Prose findings per file. core/src and tui/src files were read in full (comments and imports skipped); tests were inventoried and spot-read, not read line by line (see the Tests section). Line numbers are approximate.

# farm: per-file audit (every file read)

Findings per file, from reading the code. Line numbers are approximate. "ok" means I read it and found nothing worth reporting.

## core/src

### lib.rs
- 40 flat `pub mod` lines with no grouping; the whole crate is public API, so any rename is breaking. `fsat` is the only private, cfg-gated module.

### archive.rs
- Pre-VFS leftover (CLAUDE.md says so): `list_zip_dir` duplicates zip listing that `vfs/zip.rs` now does. Stale decision; one of the two should go.
- :47-84 each listing re-opens the zip and walks the whole central directory; navigating a big zip is O(entries) per directory change. `name.to_string()` is allocated twice per new entry (index key and result).
- `normalize` (:93) re-implements `..`/`\` handling that `vfs/path.rs` also has.

### associate.rs
- `Default` returns `new()` (with the txt/md/rs/toml/log rule) while `empty()` is truly empty: `default()` is not empty, surprising.
- :33 `if let Ok(mask)` silently drops a bad built-in mask; a const rule would not need the fallible path.
- Default rule sends only text files to the internal viewer; documents/images are decided elsewhere (`open_viewer` dispatch), so two places decide "what opens how".
- `resolve` is a linear scan of masks on every call.

### bookmarks.rs
- `add` and `set_key` both build the same empty `Bookmark { path, label: String::new(), key }` (:70, :93): extract a constructor.
- Magic `0..=9` and `key > 9` repeated 3 times (:69, :82, :196).
- Persistence: this file writes TOML with a `path_bytes` fallback, `dir_history.rs` writes escaped text lines through `state::escape_path`. Two schemes for the same "persist a path" problem.

### checksum.rs
- Algorithm data is spread over four `match` blocks (`name`, `extension`, `hex_len`, `Hasher::new`) plus `ALL`; a table of structs would be one place.
- `parse_line` (:250) accepts any hex length and `verify` compares strings, so a SHA-1 line in a `.sha256` file reports `Failed` instead of "wrong algorithm"; `hex_len` exists but is not used here.
- `hash_file` allocates a fresh 1 MiB buffer per file; verifying 10k small files allocates 10k MiB-sized vecs.
- `verify` hashes serially; `progress` is `&mut dyn FnMut` (fine) but there is no way to hash files in parallel.
- :206 lossy fallback in `format_line` silently writes a different name for non-UTF-8 names on platforms without `os_bytes`.

### command_line.rs
- ok. No undo, and the cursor is a byte index (correct but every op must re-derive char boundaries; two helper fns do).

### dir_history.rs
- `push` is `retain` + `push` + `drain`: O(n) per directory change (n = 200, fine).
- Same persistence duplication as bookmarks.rs.

### dirsize.rs
- One worker thread: directory sizes are measured one at a time even when several are requested.
- `cache` never evicts and is keyed by root mtime only; a change deep in the tree does not change the root mtime, so shown sizes go stale until `invalidate` is called (callers must remember).
- `HardLinks.seen` grows unbounded on huge trees.
- :96-116 the send / respawn / fallback-error dance is hard to follow; a `fn ensure_worker()` would flatten it.
- `tui::app::dirsizes::DirSizes` wraps this again (two layers for one feature).

### dispatch.rs
- Only `cd` is parsed; `cd -P`, `cd /d X` (Windows) and `cd..` fall through to the shell, so the panel and the shell can disagree about the cwd. Quote stripping does not handle escaped spaces.

### docs.rs
- :94 `sort_by_key(natural_key)` builds two `String`s per comparison (key is recomputed every time): O(n log n) allocations for decks with hundreds of slides. Use `sort_by_cached_key`.
- :83-115 each XML part is read into one `String` (up to 64 MiB) before being stripped; peak memory is 64 MiB per part plus the output. The `MAX_TEXT_BYTES * 2` stop is checked only after a whole part is appended.
- xlsx reads only `sharedStrings.xml`: numbers, formulas and sheet names never appear; pptx notes are skipped. The viewer shows an incomplete document with no hint.
- :76 `catch_unwind` around the PDF parser only works with `panic = unwind`; check `[profile.release]` before trusting it (not verified).
- `DocCache::store` holds the mutex while `fs::write`s; cached files are never evicted until the app exits, so a long session of F3 on documents fills temp. A `OnceLock<PathBuf>` would replace `Mutex<Option<PathBuf>>` plus the poison branch. The cache file keeps no extension of the original, so the viewer's grammar detection cannot use it.

### entry.rs
- `PanelEntry` stores `name` (lossy String), `file_name` (OsString) and `path` (PathBuf): three allocations of the same text per row; 100k-entry directories pay for it.
- `read_directory` (:232) uses `reader.flatten()`, so entries whose `readdir` item fails vanish without any error; then `symlink_metadata` per entry plus `dirent.file_type()` (extra syscall, `DirEntry::metadata` would do).
- `is_hidden` has three cfg variants plus a wrapper in `find.rs` (:162-169) that re-wraps it; `hidden_attributes` is pub but only used on Windows.
- `extension()` splits on `/` and MAIN_SEPARATOR although panel names never contain them (archive/remote paths do): unclear contract.

### find.rs
- Single-threaded walk; each candidate file allocates a fresh `vec![0; 64K+keep]` (:204).
- `contains` (:229) is a naive `windows()` scan: O(n*m), no memchr/two-way; case-insensitive only for ASCII, so Cyrillic etc. never match case-insensitively.
- Content search is bytes-only; it cannot find text in UTF-16 or legacy-encoded files even though `textenc` can decode them. Editor and search disagree about what "text" is.
- With `follow_symlinks`, `canonicalize` runs for every directory (:184).
- Cancel is checked once per chunk, not inside a large `contains`.

### frecency.rs
- `visit` calls `age`, which sums all ranks every time (O(n) per directory change; n capped at 1000, fine but wasteful).
- `query` lowercases every path on every keystroke (:162): allocate-per-entry-per-query. Cache a lowered copy.
- Score weights (4/2/0.5/0.25) are literals inside `score`.
- Zoxide score and `z` command parsing live here while `zoxide.rs` exists: split by accident, not by responsibility.

### fileops.rs
- Three unrelated jobs in one module: mkdir, rename/collision naming, and the unix `renameat2`/hard-link fallback. The syscall piece belongs next to `fsat.rs`.
- :121 `is_folded_alias` reads the whole directory to confirm a case-only rename: O(entries) per rename. On non-unix `same_entry_identity` compares `to_lowercase()` of lossy names, so it treats names that differ by Unicode folding as the same entry.
- :188-198 non-unix `truncate_name` returns the name untruncated when it is not valid UTF-8, so `numbered_name` can exceed `NAME_MAX` there.
- :243-258 the non-Linux unix fallback does `hard_link` then `remove_file`: for a moment both names exist, and a crash leaves two links.
- :271 `free_numbered_path` probes `(1)`, `(2)`, ... one `symlink_metadata` per try: O(k) syscalls when k copies already exist.

### fsat.rs
- 412 lines of `unsafe` with the same pattern repeated ten times (`entry_name` + SAFETY comment + `check(unsafe {...})`); a small macro or wrapper per syscall would cut it by a third.
- `read_names` (:302) loads the whole directory into a `Vec` and sorts it; huge directories pay memory and O(n log n) even when the caller only needs to delete.
- `Kind` has no `Symlink`; symlink-ness is a second query (`is_symlink` on `mode`): two ways to ask the same thing.
- `errno` helper (:360-411) has four cfg variants re-implementing what `Error::last_os_error` gives after a null check.
- `#[allow(clippy::unnecessary_cast)]` twice for cross-platform field widths.

### glob.rs
- `parse` (:147-218) is a 70-line hand state machine with five interacting flags (`quoted`, `in_exclude`, `pending_ws`, `cur`, `i`); hard to extend (e.g. `{a,b}` braces) without a tokenizer/parser split.
- `fold` and `unfold_upper` are the same function with upper/lower swapped; case-insensitive class matching tries three variants per char (:265).
- `match_pattern` backtracks to the last star only, so patterns with several stars are O(n*m) worst case but never exponential: fine. `Mask::matches` converts via `to_string_lossy` on every call; a non-UTF-8 name is matched against replacement characters.
- Manual `Display` and `Error` for `MaskError`; fine given the no-extra-dependency stance, but three places list the variants.

### links.rs
- `create_link` stats the target twice (`symlink_metadata` then `metadata`).
- `link_text` canonicalizes both parents (two syscalls) even when the caller already knows they exist.
- Hard link on Windows/unix both go to `fs::hard_link` with no cross-device message; the OS error surfaces raw.

### os_bytes.rs
- Non-unix `bytes`/`name` return `None` for non-UTF-8, and callers (`checksum::format_line`) fall back to lossy: the "same name" is silently changed there. Two cfg copies of every function.

### platform.rs
- `NAMES_FOLD_CASE` is a compile-time `cfg!` (Windows or macOS); macOS volumes can be case-sensitive and Linux can mount case-insensitive filesystems, so the constant is wrong for them. Folding uses `to_lowercase`, which is not NTFS's upcase table.
- `RESERVED` (:32-64) is a 33-line vertical list; a single `matches!` over upper-cased stem would be shorter.
- `shell_open` (Windows) spawns a thread per open and never calls `CoUninitialize`; harmless for a short thread, but unbalanced.
- Not testable off-Windows; `simplify_verbatim` is pure and covered, `shell_open` is not.

### selection.rs
- Selection is keyed by file name, not path: renaming a selected entry, or changing directory without clearing, loses or mismatches selection; callers must remember `retain_present`.
- `bytes: u128` for a `u64` total is overkill (sum of 2^64-sized files cannot occur on a real fs); `names()` iterates a `HashMap` so order is random and every consumer must sort.

### sort.rs
- Natural ordering exists twice here (`natural_cmp` compares in place, `natural_key` builds a byte key) and a third time in `docs.rs::natural_key`. Three implementations, three subtly different results possible.
- `prefix()` packs 16 bytes into a `u128` and `time_key` offsets by `1 << 100`: clever, but each trick needs a comment to be trusted and `compare_items` then spells out `<`/`>` by hand (:239-251) instead of `cmp`.
- `sort_indices_with_keys` `assert_eq!`s on a mismatch: a library panic where an `io`-free `Result` or `debug_assert` would do.
- `SortKeys::new` lowercases every name (`to_lowercase`, one allocation each) and builds a boxed key; fine once per listing, but `sort_entries`/`sort_indices` rebuild it per call (used by non-panel callers).

### state.rs
- `write_atomic` (:62) is used for state files and for user files in the editor. It always replaces: right for state, but CLAUDE.md's "no-replace rename" rule for user data is not what the editor gets; the temp name `.name.tmp-pid-n` stays in the user's directory (and in the panel) if the process is killed. No directory `fsync` after the rename.
- Non-unix `path_bytes` returns `None` for non-UTF-8 paths, and `to_text` callers (`bookmarks`, `dir_history`, `frecency`) `filter_map` them away: such paths silently disappear from saved state.
- `escape_path` uses `format!` per control byte; harmless but allocates.
- `StateWriter`: unbounded channel, and `Drop` joins the thread with no timeout, so quitting blocks on a slow disk/NFS home.

### textedit.rs (650 lines, over the 500 cap)
- **Mixed line endings are normalized silently.** `from_text` (:64) sets `crlf = text.contains("\r\n")`, so a file with mostly LF and one CRLF line is saved all-CRLF (and the reverse). Lone `\r` (classic Mac) is not a line break at all. Saving changes bytes the user never touched.
- **Private file briefly world-readable.** `save` (:176-185) writes the temp file through `write_atomic` with default permissions, renames it over the target, and only then calls `set_permissions`, ignoring its error. A `0600` file is `0644` for a moment, and owner/group, ACLs, xattrs and hard-link identity are lost on every save.
- **Undo can double the file in memory.** `trim_trailing_whitespace` (:137) and `replace_all` (:598) store the whole text as `removed` and again as `inserted` in one `Edit`; on a 256 MiB file that is another ~512 MiB.
- Every cursor move calls `line_len` = `chars().count()`, and `byte_of` is `char_indices().nth(col)`: O(line length) per key. Typing in a 1 MB minified line is quadratic. `splice` (:247) copies head and tail of the line and re-splits per keystroke.
- `find_next` (:538) re-folds every line into a `Vec<char>` per call; a failed search in a 1M-line file allocates 1M vectors. `replace_matches` collects the whole text into `Vec<char>` (4x size).
- `open` and `open_as` duplicate the size check with different messages ("larger than 256 MiB" vs "too large"). `open` reads `metadata` then `fs::read`: size can change in between (cap bypass), and decode makes two more copies.
- `delete` sets `self.cursor = at` after `do_edit` already left it there (:430). `insert_str` normalizes `\r\n` but not a lone `\r`.
- 13-field struct mixing document (lines, eol, encoding), view state (cursor, want, anchor) and history (undo, redo, saved_at): `History` and `Selection` would be separate, testable units, and would bring the file under 500 lines.

### textenc.rs
- Variant data lives in four places (`ALL`, `label`, `legacy`, `cycle`) for 11 variants; one `const TABLE: [(Encoding, &str, Option<&rs::Encoding>); 11]` would do. `Latin1` and `Windows1252` both exist; they differ only in 0x80-0x9F, which users will not tell apart.
- :178-181 `.map(|t| (t.into_owned(), ()))` builds a tuple with a unit only to throw it away.
- `encode` for legacy encodings calls `enc.encode` once per `char` (:246-253); encoding the whole string once and checking `had_errors` is much faster for large files.
- `guess_utf16` needs 60% of units to be ASCII-with-zero-high-byte: BOM-less UTF-16 in Cyrillic/CJK is not recognised and falls back to Latin-1 (lossless, but shown as mojibake).
- `decode` is one 80-line function with a `forced` match and a BOM match nested in each other; split by "forced" vs "detect".

### textedit_syntax.rs
- **UI-thread stall on jump.** `rows` (:86-94) fills checkpoints one interval at a time from row 0 up to the window. Ctrl+End or a search hit near the end of a 1M-line file parses every preceding row inside one `render` call. CLAUDE.md forbids blocking work on the UI thread; the viewer uses a worker for exactly this.
- Every frame re-parses from the nearest checkpoint (up to 128 rows) plus the window and clones `ParseState` (:95): nothing caches the runs of the rows on screen, so a cursor blink or a status message re-highlights the page.
- `parse` copies each line into a new `String` just to append `\n` (:121); `let _ = state.stack.apply(&op)` drops errors; `stack_role` does a `HashMap` lookup per scope per op.
- `role_at` is a free function over `RowRuns`; a `RowRuns` newtype would own it.

### tree.rs
- `DirLister` has one production implementation (`FsLister`); the tree cannot show archives or SFTP hosts even though `vfs` exists. Directory-tree browsing is outside the VFS design.
- `FsLister::list` (:50-71) does `path.is_dir()` for each symlink and `symlink_metadata` for **every** child just to ask `is_hidden`, which on unix needs no metadata: one extra stat per directory entry. `.flatten()` drops unreadable entries silently.
- Every `apply` calls `rebuild()` (full walk of the expanded tree) and `restore()` (linear `position` over `visible`); `search` (:421) builds `tree_order()` and lowercases every node name per keystroke; `set_show_hidden` calls `visible.contains` per ancestor. All O(nodes) per event; fine for hundreds of directories, noticeable at `/usr` scale.
- `Node` keeps `name` (lossy String) plus the full `path` per node; `by_path` is a third copy of the path.

### undo.rs
- `DEFAULT_CAPACITY` (50) is hard-coded and not in the config; the journal is in memory only, so undo is lost on exit.
- `Moved` and `Renamed` have identical fields; the distinction only matters to labels.

### view.rs
- Presentation (`format_size`, `format_mode`) sits in `core` next to the model; `format_mode` prints a Unix-style string even for Windows where `mode` is `None` (`?????????`).
- `Column::Git` exists but `columns_for` never returns it, so the git column is added elsewhere: two places decide the column set.

### watch.rs
- Two watchers (native + poll) with per-directory fallback and three path spellings per directory (`path_keys` does `absolute` + `canonicalize` syscalls on each `watch`). That is a lot of machinery to survive symlinked/relative paths.
- An error event with no paths, or `need_rescan`, marks **every** watched directory dirty (:57-60): one inotify overflow triggers a rescan of both panels plus the tree.
- `set_dirs` is meant to be called regularly; each call drains `stale` and does `watched.contains_key` for each directory: O(dirs) per tick, cheap but constant.
- The poll fallback rescans watched directories every 1.5 s: on a large directory over NFS that is a full `readdir`+stat sweep.

### zoxide.rs
- No cache of "zoxide is not installed": every query spawns a process and fails. Blocks for up to `timeout` on the caller's thread; check callers in `tui` (see tui/app/jump.rs).

### drives.rs
- `parse_mountinfo` does `out.retain(|m| m.point != point)` for every line: O(n²) on hosts with thousands of mounts (containers).
- `platform_drives` (:293-303) stats every non-network mount with `is_dir()` on whatever thread calls `list`; a stale non-`may_hang` mount (e.g. a dead `ext4` loop device) blocks the drive menu. `may_hang` is a prefix list (`fuse`, `nfs`, ...) that must be kept in sync with `PSEUDO` and `SYSTEM_PREFIXES` by hand.
- `path_from_bytes` (:97-104) re-implements `state::path_from_bytes`, with a lossy non-unix variant that disagrees with the original.
- `PSEUDO` (23 names) and the `SYSTEM_PREFIXES` list are policy hard-coded in code; users cannot add `/mnt/backup-staging` to the ignore list.
- Hotkeys are assigned only for digits 1-0: the 11th drive has none.
- Fourth definition of "hidden" (`is_hidden_name`, macOS) after `entry.rs`, `find.rs`, `tree.rs`.

### attrs.rs
- Two complete recursive walkers: `apply_by_path` (non-unix, path-based, symlink-race prone) and `walk_at::apply` (unix, descriptor-based). Same algorithm written twice, behaviour differs by platform; only the unix one has the "directory was replaced" protection.
- Non-unix `user_id` returns `Unsupported` and `group_id` calls `user_id("")`: a trick that gives the wrong error text for groups.
- `#![allow(deprecated)]` for the whole module just for `filetime`.

### attrs/names.rs
- Each lookup is `getpwuid_r`/`getgrgid_r`, which can hit NSS/LDAP over the network; there is no cache. Check callers: if the attributes dialog or a Detailed column resolves names per row on the UI thread, a slow directory service freezes redraws.

### attrs/walk_at.rs
- Recursive attribute changes do not stop at mount points (`Dir::is_mount_root_child` exists in `fsat.rs` and is used by delete, per its tests) so `chmod -R` / `chown -R` on a tree with a mount inside changes the other filesystem as well.
- `entry` takes seven parameters and allocates a `Vec` (`pushed`) per child just to extend the stack (:58-68); `list` is called twice on failure.
- Each directory's names are all read before any is processed (`read_names`): memory is proportional to the widest directory.

## core/src/jobs

### jobs/mod.rs
- Four near-identical enums describe one conflict decision: `ConflictPolicy` (Ask/Overwrite/Skip/OverwriteIfNewer/RenameNew), `ConflictAnswer` (+Cancel), `worker::Decision` and `worker::Resolved`. `ask_conflict` maps answer to policy by hand (`worker.rs:414-421`).
- `JobSpec` mixes local jobs (`Copy`, `Move`, `Delete`, `Trash`, `Undo`, `Pack`) with five VFS/remote ones that carry a `Vfs` handle; `Extract` is also "Download" when the source is SFTP (decided in `describe`, :333). Job kind depends on a runtime property of a path.
- `describe` formats UI text (arrows, verbs) inside `core`.
- `JobEvent::Progress` clones a `Progress` (with a `PathBuf`) every 50 ms, and `manager::track` clones it again: two allocations per event per job.

### jobs/manager.rs
- `jobs: RefCell<BTreeMap>` so that `cancel(&self)`, `active(&self)`, `try_events(&self)` can mutate: interior mutability used to keep `&self` signatures; `JobManager` is therefore `!Sync` by accident.
- Only Copy/Move/Extract/Pack/Upload go through the serial lane. Delete, Trash and Undo each get their own thread (unbounded; no pool), so ten queued deletes run concurrently on one disk.
- Two cancel paths: the `AtomicBool` and a `Reply::Cancel` message; `worker::drain_stale_replies` has to reconcile them.
- `Drop` sets cancel flags but does not join: the process can exit mid-copy and leave `.farm-part` files behind.
- `active()` clones every label and `Progress` on each call.

### jobs/plan.rs
- `scan` walks the whole source tree to compute totals, then `transfer::run` walks it again to copy: every copy/move pays two traversals (stat per entry twice).
- `same_entry` duplicates `fileops::same_entry_identity` line for line (dev/ino on unix, lowercase path elsewhere); `ends_with_separator` repeats the `char::from(byte)` separator test also used in `fileops::validate_name`; `read_names` duplicates `fsat::Dir::read_names` and the one in `delete_at.rs`.
- `resolve_lenient` calls `canonicalize` once per missing ancestor.
- `scan` uses `entries.flatten()` and `let Ok(meta) = entry.metadata() else continue`: unreadable entries are not counted and not reported, so the totals shown in the progress bar can be too small.

### jobs/worker.rs
- `Ctx` carries 12 fields and doubles as progress sink, error policy, conflict policy and cancellation: a god-object for jobs. `resolve_conflict` and `resolve_conflict_with` and `decide_conflict` and `ask_conflict` form a four-deep call chain for one decision.
- `catch_unwind(AssertUnwindSafe(...))` only works with `panic = unwind`; a panicking job reports "internal error" with no path or backtrace, so the user cannot tell which file crashed it.
- `attempt` retries forever while the user answers Retry; fine, but there is no bound for headless callers (tests, future CLI) because an unanswered `Error` blocks `recv()` forever if the manager outlives the UI.

### jobs/transfer.rs
- **Move across devices does not `fsync`.** `stream` (:380-415) writes the temp file, renames it, then `remove_non_dir` deletes the source. Nothing syncs the destination first, so a power loss right after a cross-filesystem move can lose the only copy. `state::write_atomic` does `sync_all`; the job copier does not. This is against CLAUDE.md's "never lose user data".
- Copy is a user-space 1 MiB read/write loop: no `copy_file_range`, `clonefile` or reflink, so same-filesystem copies on btrfs/XFS/APFS are slow and use real space. Ownership, xattrs and ACLs are not copied (only mode and times).
- `is_zero` blocks become holes (`seek`), so a copy of a fully-allocated zero-filled file turns sparse: same bytes, different disk use. `is_zero` itself compares the slice to itself shifted by one (:423): clever, undocumented.
- `ctx.progress.current = Some(src.to_path_buf())` allocates per entry.
- Three small enums (`Flow`, `DirStep`, `Placed`) plus `Frame`, `Transfer` and `Ctx` thread through five methods; control flow is correct but takes a long read to verify. Near the 500-line cap.
- `#![allow(deprecated)]` for the whole file.

### jobs/remove.rs
- `run_delete` runs the double traversal (`plan::scan` then delete). The non-unix `by_path` module (:64-157) is a second deletion walker; the unix one is `delete_at.rs`. Same pattern as `attrs`.

### jobs/revert.rs
- Undo of a trashed or moved item reuses the full `Transfer` copy machinery, then `move_back` clears `ctx.undo` as a hidden side effect (:243). Callers cannot tell from the name that history is dropped.
- `group_start`, `first_occupied` and the double `reverse()` of `left` (:49-58) encode ordering rules that are hard to verify by reading; they need the tests in `undo*.rs` to be trusted.

### jobs/staging.rs
- `make_symlink` duplicates `links.rs::symlink` (same three cfg variants).
- Temp files `.farm-part-<pid>-<n>` live in the user's destination directory; a crash leaves them behind (and `.gitignore` already has to know about them).

### jobs/trash.rs
- Two trash implementations: a hand-written freedesktop one for Linux/BSD (with `Undo` support through `.trashinfo` records) and the `trash` crate for Windows/macOS. On those two `move_to_trash_undoable` returns `None`, so **Ctrl+Z after delete only works on Linux**; the README/help should say so, and the macOS comment admits the loss of "Put Back".
- `mount_point` (:224) finds the mount by walking up parents and comparing `st_dev` (one `stat` per ancestor), which is wrong for bind mounts of the same device, and `/proc/self/mountinfo` is already parsed in `drives.rs`.
- `local_timestamp` is an `unsafe` `localtime_r` call; no `directorysizes` cache and no size cap or purge, so the trash grows without bound.
- 360 lines of which the `freedesktop` submodule is most; it is a self-contained unit that belongs in its own file.

### jobs/extract.rs (534 lines, over the cap)
- The "write a temp file chunk by chunk, subtract on failure, set mode/times, persist" routine appears here (`place`), in `transfer.rs` (`stream`/`copy_leaf`) and in `upload.rs`: three copies of the same loop, each with its own `buf` (`vec![0; 1 << 20]` here, `CHUNK` there) and its own `bytes_done -= copied`.
- No `fsync` before `persist`, same as `transfer.rs`.
- `ensure_dir` (:399) re-checks every path component with `symlink_metadata` for **every file**: O(depth) syscalls per extracted file; a set of already-verified directories would remove them.
- `plan` keeps `inner`, `entry`, `target` and `shown` per item (four allocations per entry); `files` then builds a `HashMap` and a `Vec` of cloned `VPath`s from the same list; `order.dedup()` removes only adjacent duplicates.
- SFTP downloads open and read files strictly one at a time (`open_c` per file), no pipelining, so many small remote files are latency-bound.
- `fatal` classifies errors with `is_limit_error`/`is_cancelled` helpers that inspect the error value: stringly-typed control flow.
- Dir mtimes from the archive are never restored (created dirs get "now").
- `link` (:444-504) and `make_link_at` repeat the temp-symlink-then-rename dance twice.

### jobs/delete_at.rs
- `open_parent` is copied verbatim from `attrs/walk_at.rs` (identical function). `Frame` is the fourth `Frame` struct in `jobs` (`transfer`, `delete_at`, `remove::by_path`, `walk_at`), each with `path`, `names: IntoIter<OsString>` and a `complete` flag: a generic directory-walker would serve all four.
- Mount check is good (`is_mount_root_child`, fallback `st_dev`); not shared with `attrs`/`transfer`.

### jobs/pack.rs (478 lines)
- **Archives always get mode 0644.** After writing the `0600` temp file, `run` calls `set_permissions(0o644)` (:115-119), ignoring the user's umask. Packing a private folder (`umask 077`) produces a world-readable archive.
- `tar_header` uses `HeaderMode::Complete`, which stores uid, gid and the user/group *names* in the archive: local account names leak into files that are meant to be shared.
- `copy_file` allocates and zeroes a fresh 1 MiB buffer per file (:205): packing 100k small files zeroes 100 GB. Allocate once per job.
- Machinery for `.tar.zst`: `io::pipe`, a compressor thread, `SafeRead`, `SafeWrite`, `Mutex<Option<io::Error>>`, `catch_unwind`, plus `Fixed` and `Progressed` readers: six wrapper types because `ruzstd::encoding::compress` has no error-returning writer. It is pure-Rust `Fastest` only, so ratios are poor compared with real zstd.
- The "archive inside folder being archived" check (:70-76) uses lexical `starts_with`, so a symlinked path to the same folder passes.
- `link_target` is a one-line wrapper over `fs::read_link`.
- Zip times are converted to UTC civil time; zip stores local time, so entries are off by the UTC offset.

### jobs/upload.rs
- Sequential, one file at a time, with an `exists_c` round trip before each file and up to 10 000 (`free_name`) when renaming: latency-bound for many small files.
- Local symlinks are skipped on upload ("not copied to the host") while local copy preserves them: inconsistent.
- `remote_name` requires UTF-8, so non-UTF-8 local names are refused with a generic message.
- Fourth copy of the 1 MiB read/write loop (`place`, :262-278); `place` is 110 lines nested 5 deep. `set_attrs_c` failure (mode/mtime) is silently ignored.

### jobs/remote.rs
- **Double round trips on remote delete.** `list_c` already returns the children's entries, but the code keeps only `k.name` (:71-75), pushes the path and then calls `lstat_c` for each child again. Deleting a tree of N entries costs N extra network calls.
- The whole remote tree is held in `plan` before anything is deleted; `mkdir` does one `exists_c` per path component.

## core/src/vfs

### vfs/mod.rs (637 lines, over the cap)
- `Backend` is a leaky abstraction: besides the three real operations (`read_dir`, `stat`, `open`) it carries `hidden`, `is_read_only`, `is_remote`, `read_dir_cached` and **`as_sftp()`**, an escape hatch to the concrete SFTP type. `jobs/extract.rs` and `jobs/upload.rs` branch on `as_sftp()` and call `_c` methods that are not on the trait, so the "backend" is two things sharing a name.
- `Vfs` is a facade over six `Mutex`es (`backends`, `sftp`, `files`, `temp`, plus `seq` and a `OnceLock`) and does four jobs: archive backend cache, SFTP connection registry, temp materialization, and local fallback (`read_dir`/`stat`/`open` special-case `Location::Local` themselves).
- The backend cache (`backends`) is never trimmed: every archive visited keeps its parsed index in memory until `clear()`; a 1M-entry archive stays resident after you leave it. SFTP files are not cached at all, so F3 on the same remote file downloads it again each time, while archive members are cached in `files` for the life of the session.
- `materialize_capped` (:437-521) is 85 lines doing cache lookup, size cap, link/dir/encrypted refusal, temp dir, guarded copy, read-only chmod and bookkeeping. It deserves splitting.
- `local_read_dir` (:628) does `symlink_metadata` + `read_link` for each entry and silently drops failures: the fourth directory-listing implementation (`entry::read_directory`, `tree::FsLister`, `find`, this one), each with different error handling.
- `copy_cancellable` allocates a fresh 1 MiB buffer per call.
- `pub(crate) use zip::civil_from_days`: date arithmetic lives inside the zip backend and is imported by `jobs/pack.rs`; it belongs in a small shared time module.

### vfs/location.rs
- `Location::Sftp` is mapped onto a `PathBuf` with a NUL-prefixed pseudo directory (`"\0sftp{host}"`, `SFTP_MARK`) so panels, which hold a `PathBuf` cwd, can carry it. That magic string is parsed back in several places; a real enum in `PanelState` would not need it.
- `display_path()` and `shown()` are two similar presentation methods; six one-line accessors (`as_local`, `sftp`, `backend_path`, `archive`, `inner`, `host_path`) exist so callers avoid `match` — each caller then handles `Option`s instead of variants.
- `file_name()` returns a lossy `String`.

### vfs/path.rs
- `VPath(String)` is UTF-8 only: tar/zip entries and remote names that are not UTF-8 cannot be represented and are lossily converted or refused.
- Lexical path-escape logic is written four times: `archive.rs::normalize`, `VPath::from_entry_name`/`resolve_link`, `jobs/extract.rs::climbs_after_descending`, `panel::normalize_lexically`. A single audited function would be safer than four.
- `join`/`strip_prefix` allocate new Strings on every call; `components()` re-splits each time.

### vfs/external.rs (518 lines, with tests)
- **Quadratic extraction from solid 7z/rar.** `Backend::read_many` falls back to `open` per member, and `open` spawns `7z x -so <archive> <name>` for each. On a solid archive every spawn decompresses everything up to that member: extracting N files costs O(N²) decompression and N process launches.
- **Pipe deadlock risk.** `run_listing` pipes stderr but reads it only after stdout reaches EOF (:88-102); a tool that writes more than the pipe buffer (64 KiB) to stderr blocks while farm waits for stdout. `ChildReader` has the same order. Also `out` (the listing) has no size cap although `Limits::max_entries` exists.
- Listing is scraped from `7z l -slt` and `bsdtar -tvf` text. Locale, tool version and file names containing newlines or ` -> ` change the output; `parse_7z_time` treats the listed time as UTC although 7-Zip prints local time. `NO_PASSWORD` passes a fake password on the command line.
- Names with `*`/`?` (or `[`/`\` for bsdtar) are refused because the tools treat them as wildcards: some legitimate files cannot be opened.
- `find_tool` re-walks `PATH` for each `Vfs`.

### vfs/format.rs
- Two detection paths: `has_archive_suffix` (name, used by panels to decide "enter") and `detect` (magic bytes, used to open). `.jar` is a suffix but detected by magic as zip, `.tbz`/`.txz` suffixes exist, and the two lists can drift.
- `detect` opens the file twice for compressed tars (head read, then `decoder` on a second `File::open`).
- Zstd uses the pure-Rust `ruzstd` decoder with a hand-written multi-frame wrapper (`ZstdReader`); it is several times slower than libzstd on large archives, and the wrapper re-creates a decoder per frame.

### vfs/index.rs
- Each entry's path is stored three times (`Node.path`, the `by_path` key, and `entry.name` as the last component). With the 1,000,000-entry limit that is hundreds of MB.
- `ensure_parents` allocates a `Vec<&str>` and a new `VPath` string per path level per entry: O(depth) allocations for each of up to a million entries.
- `read_dir` and `walk` clone every `VfsEntry` (with `name` String) on every call; a directory listing of a big archive directory is re-cloned on each redraw unless the panel caches it.

### vfs/limits.rs
- Control flow by error *type*: `LimitExceeded`, `Cancelled`, `NotLoaded` are marker types boxed into `io::Error::other`, with `is_*` helpers using `downcast`. Three of them, exported, plus `Guard::cancel` (a field that is initialised to `None` and, in the search I ran, never assigned: dead state).
- Four reader wrappers (`Counting`, `Guard`, `CancelRead`, `Exact`) that each re-implement "count bytes and check a flag"; `Exact` hashes with CRC and also does the size check.

### vfs/single.rs
- `open` decompresses the entire `.gz/.xz/.zst/.bz2` into `io::sink` just to learn the uncompressed size (:43), then `open_stream` decompresses it again when read. F3 on a big compressed file pays two full decompressions; the limit (`max_total` 1 TiB) allows hours of work before the guard trips.
- `read_dir`/`stat`/`walk`/`hidden` are four lines of delegation to `self.index` copied from the other backends (see below).

### vfs/tar.rs
- Opening a member of a **compressed** tar decodes from the start up to its offset (`open`, :171-172): F3 on the last file of a 5 GiB `.tar.gz` decompresses 5 GiB. `read_many` has a good single-pass path, but plain `open` does not share it.
- Listing a compressed tar needs one full decompression pass (unavoidable, and cancellable), repeated again if the backend cache entry is dropped.
- `open_by_pass` (sparse files) spawns a thread per open and discards the thread's `io::Result`; the reader just sees an early EOF, which `Exact` reports as "ends early" instead of the real error.
- Non-UTF-8 names are `lossy`-decoded, so two distinct names can collapse into one (`hidden`: "duplicate name").

### vfs/zip.rs
- `days_from_civil`/`civil_from_days` are general date math but live here and are imported by `external.rs` and `jobs/pack.rs`: one more reason for a `time` helper module.
- `Mutex<ZipArchive<File>>` is held only to read raw header fields in `open`; every member open then reopens the file (`File::open` per entry). Fine, but the mutex and the reopen together mean the stored `ZipArchive` exists only for that.
- Compression methods are an `if/else` chain on `method ==`; AES and ZipCrypto entries are refused outright (`encrypted`).

### Cross-file: the four archive backends
- `SingleBackend`, `TarBackend`, `ZipBackend` and `ExternalBackend` each contain the same 4 delegating methods (`read_dir`, `stat`, `walk`, `hidden`) and the same "is it a file / encrypted / has data ref" prelude in `open`. An `IndexedBackend` trait with defaults (or the `Index` implementing `Backend`) would remove about 60 lines and a class of drift bugs.

## core/src/vfs/sftp

### sftp/mod.rs
- `parse_sftp_url` returns `Option<Result<SftpUrl, String>>` (None = "not an sftp URL", Some(Err) = bad URL): a double wrapper that forces every caller to handle three outcomes; a small enum would be clearer. Errors are `String`s.
- `SshSettings::from_env` reads `HOME`/`USER`/`USERNAME` from the environment directly (no `getpwuid`), so `sudo -u`/`su` sessions with a stale `HOME` read the wrong `~/.ssh`.
- `valid_host` admits `%` and `_` and the URL parser is hand written (50 lines); cases such as userinfo containing `@` rely on `rsplit_once`.
- `SftpHost` is used as a map key, a path component (`Location::sftp_root`) and a display string (`user@host:port`): three roles for one struct, only one of them a real identity.

### sftp/backend.rs (557 lines, over the cap)
- **Hidden-name list is shared state.** `list_c` overwrites `shared.hidden` on every listing (:238), and `Backend::hidden()` returns whatever was listed last. With two panels on the same host in different directories, the "N names hidden" notice can describe the other panel's directory.
- N+1 round trips: for every symlink in a listing `list_c` calls `read_link` and `metadata` one after the other (:219-223), serially; a directory with many links costs two extra round trips each.
- The directory cache is an unbounded `HashMap<VPath, Vec<VfsEntry>>`; `list_c` clones the vector to store it and again to return it.
- `conn()` holds the `reconnecting` mutex across the whole `connect::open` (up to `connect_timeout`, 20 s, plus possible prompts), so every other operation on that host blocks behind it.
- Every operation repeats the same 6-line pattern (`let p = remote_path(path); self.run(&format!(...), cancel, retry, |s| { let p = p.clone(); async move {...} })`) twelve times, allocating a `format!` label and a cloned path per call and per retry; one helper or macro would remove ~100 lines.
- `rename_noreplace_c` falls back to "check `exists_c`, then `rename`" (:454-461) on servers without the hardlink extension; the gap lets a file created in between be replaced on servers whose `rename` overwrites.
- `NEVER` (a `static AtomicBool`) is passed as the "cancel" for the synchronous `Backend` trait methods, so those calls can block for up to `op_timeout` (30 s) and cannot be cancelled; any caller on the UI thread freezes the UI.

### sftp/connect.rs
- `resolve` re-reads and re-parses `~/.ssh/config` for every URL (`resolve_host` is called from `connect_sftp` and from UI code that only needs the host name): disk I/O per call; the parsed config is not cached.
- `handshake` re-reads `known_hosts` on every connect and again for the second handshake after the user accepts a new key (two connects for one first-time connection).
- No `ProxyJump`/`ProxyCommand` handling is visible in `Target` (only `HostName`, `User`, `Port`, identity files), so hosts that need a bastion cannot be reached even though plain `ssh` works from the same config.
- `Client::check_server_key` is clear, but the verdict is passed out through an `Arc<Mutex<Option<Verdict>>>` because the handler cannot return data: a side channel the whole function then has to join with the connect result (`match (result, decided)` with 6 arms).

### sftp/auth.rs
- Method order is fixed: none, agent, each key file (one round trip per key, passphrase prompt per encrypted key), keyboard-interactive, password. A user with many keys in `~/.ssh` can trip the server's `MaxAuthTries` before the right key is offered.
- `ask_secret` moves the secret out of the `Zeroizing` wrapper into a plain `String` (:222) that is passed to russh and then dropped without zeroing: the password stays in freed heap memory. `load_key` zeroizes the key *file text* but not the decrypted passphrase.
- No agent support off unix (`#[cfg(not(unix))] fn agent` returns false): Windows OpenSSH agent users must type passwords.
- Seven near-identical methods (`none`, `agent`, `with_key`, `interactive`, `password`...) each wrap the same `step(...)` closure pattern with `(h, r)` tuples, threading the handle in and out: a consequence of `rt::call` needing `'static` futures.

### sftp/io.rs
- **Download throughput is latency-bound.** `RemoteReader::read` issues one `read` of at most 256 KiB, waits for it, copies it (`vec![0; want]` then `copy_from_slice`), and only then asks for the next block: no read-ahead. At 100 ms RTT that is roughly 2.5 MB/s regardless of bandwidth. `RemoteWriter::write_all` likewise copies each chunk (`data.to_vec()`) and awaits it before returning.
- `is_dead` treats `TimedOut` as a dead connection, so one slow operation on a healthy link (a huge directory listing) makes `run` drop the session and reconnect.

### sftp/rt.rs
- One single-threaded Tokio runtime ("farm-ssh") serves **all** SFTP hosts; a CPU-heavy step (key exchange, large directory parse) on one connection delays reads on every other. Each call also spawns a task, allocates a sync channel and polls every 25 ms from the caller's thread.
- `HANDLE: OnceLock<io::Result<Handle>>` stores the failure forever: if the runtime thread fails to start once (resource limit), SFTP is dead for the rest of the process.

### sftp/known_hosts.rs
- `check` and `known_algorithms` each re-parse the whole `known_hosts` text (`entries_for`) per connect; a 5,000-line file with hashed entries computes an HMAC-SHA1 per entry twice.
- `append` is read-modify-write through a temp file (:229-252): if `ssh` (or another farm) appends between the read and the rename, that line is lost. `O_APPEND` on the real file avoids it; the temp-file approach was chosen for atomicity but trades away concurrent safety.
- `names_match` decides "hashed" if *any* entry in the comma list starts with `|1|` and then ignores the plain ones: mixed lists never match plain names.
- New hosts are always written in plaintext even when the user's ssh config says `HashKnownHosts yes`.

### sftp/ssh_config.rs
- Parses `Host`, `HostName`, `User`, `Port`, `IdentityFile` only; `Match`, `Include`, `ProxyJump`, `ProxyCommand`, `IdentitiesOnly`, `CertificateFile` end up in `unsupported`. The list is collected, but nothing in `connect.rs` shows it to the user, so a `ProxyJump` host fails with a plain connection error.
- `glob` (:34) is a third wildcard matcher (after `glob::Mask` and the quick-search prefix match); it allocates two `Vec<char>` per pattern per call.
- The file is re-read and re-parsed per connection (see `connect::resolve`).

## core/src/config

### config/mod.rs
- Data types only, but `KeyBinding.action` is `&'static str`: actions are strings validated against `ACTIONS` at parse time, then matched again as strings in `tui/src/keymap.rs`. A typo in the second place compiles.
- `JobsConfig` is a struct with one `bool`; `UiConfig` has nine fields, two of which (`confirm_delete`, `confirm_trash`) are checked in different layers.
- No reload: config is parsed at start; `edit_config` opens the file but changes need a restart.

### config/keys.rs
- `ACTIONS` is a hand-kept list of 88 strings (including `set_bookmark_0` .. `set_bookmark_9`, ten names for one parameterized action) searched linearly by `action()`. It is the first of the four places a new shortcut must be declared (names here, enum in `tui/keymap.rs`, defaults in `defaults.rs`, help rows).
- `Key` mirrors crossterm's `KeyCode` and `KeyChord` mirrors `KeyEvent`; the mapping lives in `tui/keymap.rs`. `NAMED` mixes aliases (`enter`/`return`, `del`/`delete`) used both for parsing and for printing, so display picks the first alias by table order.

### config/defaults.rs
- `DEFAULT_KEYS` is parsed on every start by `default_bindings`, which `filter_map`s parse errors away: a typo in a default silently removes that shortcut. A test (`defaults.rs:178`) checks some of them, but the production path never reports.
- Several defaults are chords that `terminal_limit` itself documents as unreachable on legacy terminals: `ctrl+m` (multi_rename, arrives as Enter), `ctrl+[` (arrives as Esc), `ctrl+\` (arrives as `ctrl+4`, which is bound to view_detailed). `term.rs` pushes `DISAMBIGUATE_ESCAPE_CODES`, so they work in kitty-protocol terminals only; the help screen marks them, but the Far default keymap ships with shortcuts that are dead in Windows conhost, tmux without extended keys and many others.
- `ctrl+f` (fullscreen) shadows readline-style "move right" for anyone who uses the command line that way; `alt+enter` is bound twice in spirit (also the Far "full screen" key) but only one is documented.

### config/values.rs
- `ANSI` colour names are a 16-line vertical list; `color` re-implements case/underscore normalization already done in `theme`. `validate_date_format` formats a sample date and discards it: fine, but `chrono` is a dependency just for that validation plus formatting.

### config/sections.rs
- `parse` is one 60-line `match name` dispatching to section parsers; `ui()` is a 60-line `match` where each field repeats `if let Some(text) = ctx.string(..) { match values::x(text) { Some => set, None => ctx.error(format!(..)) } }`. A table-driven field descriptor (name, kind, setter) would remove ~150 lines across sections/media/rules.
- `Ctx::position` scans the text from byte 0 twice (rposition + count) per diagnostic: O(diagnostics × file size); negligible at the 1 MiB cap but quadratic in a pathological file.
- `keys()` warns that `"none"` on a chord without a default is a no-op, but calls `default_bindings()` (re-parses ~100 strings) once per `none` entry.
- A syntax error returns `Config::default()` for the *whole* file: one stray quote discards the user's valid associations/menu/keys (the doc text says "an invalid value leaves that one setting at its default", which is only true for type errors, not TOML syntax errors).

### config/rules.rs
- `association`, `highlight` and `menu_entry` each hand-roll "loop keys, track `has_x`/`bad` flags, then report missing" (three variants of the same state machine, with subtly different flag handling: `bad |=`, `has_mask`, `has_command`).
- `highlight`: an entry with an invalid `fg` returns `None` silently dropping the rule after an error; an entry with `bold=false` and no `fg` warns but one with a bad `fg` and `bold=true` keeps the bold part.

### config/media.rs
- Misnamed: holds viewer, preview and panel *config types and parsers*; "media" fits only `ImagePreview`. `parse_size` handles K/M/G but not T and slices `&t[..t.len()-1]` by byte (safe only because the suffix is ASCII).
- `PanelConfig` has a single field (`git_status`) and `JobsConfig` one (`serial`): types whose only purpose is a TOML section name.

### config/paths.rs
- `Platform` re-implements what `cfg!` gives at compile time and what `platform.rs` already exposes; `candidates` takes an `env` closure only for tests. On Unix it also never consults `$XDG_CONFIG_DIRS`.

### config/template.rs
- A 150-line string literal generated by `.replace("{themes}", ...)`: the defaults it documents (`theme = "darcula"`, `date_format`, `default_view = "full"`) are duplicated from `UiConfig::default()`, `DEFAULT_DATE_FORMAT` and `ViewMode::default()`; a test can catch drift but the compiler cannot.
- The text says F9 > Edit config "reloads it when the editor exits", which contradicts `config/mod.rs` having no reload path unless the TUI handles it; verify in `tui/src/app`.

## core/src/panel

### panel.rs (499 lines, at the cap)
- `PanelState` is a 14-field god object: listing (`raw`, `keys`, `view`), cursor/scroll, sort, filter, hidden flag, selection, history (`prev_dir`), change highlighting (`recently_changed`), temp-list mode (`list`) and archive/remote navigation (`frames`) all mutate each other. Mode checks (`self.list.is_some()`, `is_virtual()`, `is_remote_root()`) are sprinkled through `change_dir`, `go_parent`, `enter_cursor`, `refresh`: a state pattern or an enum of "where the panel is" (dir, list, archive stack, remote) would replace the scattered conditionals.
- `scroll_offset` and `view_mode` are `pub` fields while everything else has accessors: inconsistent encapsulation; `scroll_offset` is mutated both by `ensure_visible` and by outside code.
- `from_listing` starts with `show_hidden: true`, `open` therefore shows hidden files until a caller flips it (config default is false): the default is the opposite of the user-facing default, relying on every caller to set it.
- `quick_search` lowercases the whole name per entry per keystroke (`flat_map(char::to_lowercase)`), O(n × name) per key on 100k-entry directories, on the UI thread.
- `select_name` is a linear scan; `rederive` (sort/filter/hidden toggle) calls it, and `restore_cursor` calls it again, so cursor restoration is O(n) each.
- `page_down`/`page_up` update `scroll_offset` by a page *and* then `ensure_visible`: two sources of truth for scrolling, which is why `page_up` at the top clamps through two paths.
- `normalize_lexically` is the third lexical path normalizer (also in `vfs/path.rs` and `jobs`); it collapses `..` past symlinks, which is wrong for real directories that are symlinks (documented elsewhere as accepted).
- `change_dir` reads the new directory *before* committing (`read_directory(&dest)?` then `install_listing`), on the UI thread: a slow NFS mount or a 500k-entry directory freezes input. The jobs rule says disk I/O beyond one metadata call must go through a worker; panel listing is the largest exception to it.

### panel/list.rs
- `list_entries` does `symlink_metadata` per path serially, on the UI thread (refresh of a panelized list of 10k paths on a slow disk blocks). Duplicates are removed with a `HashSet<&Path>` on raw paths (not canonical), so `a/../b` and `b` appear twice.
- `refresh_list` and `panelize` both rebuild everything with no diffing beyond `apply_refresh`.

### panel/refresh.rs
- `apply_refresh` builds a `HashMap` of old entries per refresh (fine), but `refresh` re-reads the whole directory on every watcher event; a build directory with churn triggers full re-read + re-sort + re-view each time, with only a debounce upstream.
- `differs` ignores `mode`, `link target` and `hidden`, so a `chmod` or a retargeted symlink is not reported as modified and the panel shows stale permission columns until the next structural change.
- `relocate` silently moves the panel up when the directory vanished; there is no notice besides `relocated` in the report (callers must show it).
- An inline `// Selected names whose size changed...` comment is a narrative comment the CLAUDE.md rule discourages (one of the very few).

### panel/select.rs
- Seven near-identical loops (`select_mask`, `deselect_mask`, `invert_selection`, `select_all`, `select_where`...) differ only in the predicate and the action: a single `for_each_selectable(|entry| ...)` helper would shrink the file by half.
- `deselect_mask` does not skip `is_parent` (harmless) while its siblings do: inconsistent.
- `targets()` allocates via `filter(is_selected)` and iterates the *view*, so files hidden by a later filter (selection survives `rebuild_view` only for visible names - it removes invisible ones) are dropped from the selection silently when hidden-toggle is flipped; the user-visible effect is "selection vanished after Ctrl+H".

### panel/archive.rs
- `Frame.local_dir: Option<PathBuf>` is a flag that means "this frame is remote (SFTP), not an archive": a boolean smuggled in an `Option`. The same test `f.local_dir.is_some()` is repeated in archive.rs (4 times) and remote.rs (5 times). A `FrameKind { Archive, Remote { local_dir } }` enum would make the two worlds explicit.
- Remote and archive navigation share one struct and one `frames` vec, and archive-inside-remote relies on frame order (`rev()` search in `location_of`/`archive_target`); correct, but only the tests hold that invariant.
- `archive_target` is called by `change_dir` and `refresh_archive`; for an archive it calls `backend.read_dir` synchronously on the UI thread (a tar.gz listing can take seconds on first open). For SFTP it uses `read_dir_cached`, meaning a refresh of a remote panel reads from cache only: the refresh path must be fed by a separate job, otherwise a remote panel can show stale data forever (verify in `tui/app`).
- `rows()` converts every `VfsEntry` into `PanelEntry` with `dir.join(&e.name)` allocation and a `String`->`OsString` copy; it also sets `broken: false` for symlinks without checking.
- `refresh_archive` calls `symlink_metadata` on the archive's host path on every refresh: fine, one stat.

### panel/remote.rs
- `open_remote` clears all frames (an SFTP session opened from inside an archive loses the archive stack without notice); `remote_host`/`remote_backend`/`is_remote_root` each repeat `frames.first().filter(local_dir.is_some())`.
- `clamp_remote`/`resolve_target` exist so `cd ..` cannot leave the remote root, but `normalize_lexically` still decides `..` handling for remote paths where `a/symlink/..` is not equal to `a/`; the remote side resolves differently.
- `display_dir` formats `self.location().to_string()` per call; it is called from the renderer each frame (allocation per panel per frame).

## core/src/rename

### rename/mod.rs (418)
- Fourth copy of Howard Hinnant's civil-date algorithm (`Date::from_time`), next to `vfs/zip.rs` (`civil_from_days`) and `jobs/pack.rs`/`external.rs`; `Date` exists only for `[Y]/[M]/[D]` tokens. `chrono` is already a dependency, so the algorithm is both duplicated and unnecessary.
- `from_path` passes UTC offset `0`, so `[Y][M][D]` use UTC dates, not local: a file modified 23:30 local on Dec 31 can get next year's `[Y]`.
- `fold` lower-cases via `to_string_lossy().to_lowercase()` on Windows/macOS; non-UTF-8 names fold to a lossy string (two distinct names could collide to one key).
- `plan_with` runs `exists` (one `symlink_metadata`) per item on the calling thread: rename preview of 5,000 files recomputes the plan with 5,000 syscalls on every keystroke in the dialog if the UI calls it per edit.
- `problem_of` is O(problems) per row per frame (called from rendering for each row): quadratic for a big batch.
- `RenamePlan.items: Vec<(PathBuf, OsString)>` is an anonymous tuple used everywhere; `ProblemKind::Duplicate(usize)` stores the other index, and the plan pushes two problems per duplicate pair (three entries share a name → the counts grow quadratically? only pairs against the first, so linear).

### rename/apply.rs
- Cycle breaking is a hand-written DFS with `State { Pending, Visiting, Done }`; correct, and rolled back via `steps`, but the temp name `.farm-rename` is then lost if farm dies mid-batch (crash leaves a `.farm-rename*` file and no journal; undo history is in memory).
- `rename_all` returns an error for any pair with different parents, though `rename_entry` presumably supports moves; the type `(PathBuf, PathBuf)` makes that constraint invisible to callers.
- `roll_back` rolls back in reverse but ignores that a failed rollback step leaves a half-renamed batch; the error lists it, the data stays correct.

### rename/editor.rs
- Fine. `names_to_text` / `parse_edited` reject names containing `\n`; a name with only whitespace is rejected as blank. Names with trailing spaces are preserved on write but compared after a `trim`? No: lines are taken as-is, but blank lines are *skipped*, so deleting a line shifts every later name onto the wrong file only if the count still matches (an added blank + a deleted line is silently accepted). Mitigation is the shown plan.

### rename/template.rs
- `Counter` and date tokens use `format!` per file; `Transform::apply` allocates three `String`s per file. Fine at this size.
- Template tokens are positional single letters (`[N]`, `[E]`, `[C:3]`, `[Y]`, `[M]` ...): `[M]` is month, and nothing in the error path warns when `[X]` is unknown (kept literally), so a typo produces a literal `[X]` in the new names, visible only in the preview.
- `title_case` treats every non-alphanumeric as a word boundary, so `don't` becomes `Don'T`.

## core/src/compare

### compare/mod.rs (380)
- `compare_dir` recursion uses `rel` joins and `fs::symlink_metadata` for both sides per name (two stats per entry); fine, but the whole result is returned as one `Vec` after the walk: no streaming, so the UI sees nothing for a 500k-file tree and the UI must wait for a job to finish.
- Case-fold handling is split between `keyed_sides`, the `rn.is_some_and(|n| Some(n) != ln)` branch that descends "under its own name", and `compare_folding`: three places for one rule.
- Content mode reads both files with two 1 MiB buffers allocated per call (`same_content` allocates `vec![0; CHUNK]` twice per file pair): a million small files means two million 1 MiB allocations.
- `Content` mode falls back to `differs_by_time()` for different-content files, so "newer" is a metadata guess even in content mode; fine but surprising.
- Symlink loops: `symlink_metadata` is used, so directories behind links are not followed: right.

### compare/sync.rs
- `sync_jobs` groups copies by `(direction, dest dir, replace-policy)` in a `BTreeMap` and then `.rev()`s it; order of jobs is derived from tuple ordering (`bool` first), an accidental contract (documented only by tests).
- Trash actions use `ConflictPolicy::Ask`, but trashing has no conflicts: the policy is meaningless there.
- `as_dir` appends the separator by checking `to_string_lossy().ends_with(...)`: lossy conversion on non-UTF-8 paths is harmless here but allocates a `String` per call.
- A Left-only directory with children yields one CopyToRight for the dir plus entries for each child (since `compare` lists recursively inside a one-sided dir? it does not recurse into LeftOnly dirs), correct; but a user who cycles a LeftOnly dir to `TrashLeft` trashes the whole subtree on one keypress with no per-item count shown in `SyncItem`.

## core/src/git

### git/mod.rs (373)
- Hand-written parser for `git status --porcelain=v2 -z`: handles `1`, `2`, `u`, `?`, `!` and header lines. Unknown record types are silently ignored (`_ => {}`), including future ones; a parse error on any record aborts the whole report, and the panel shows no git info.
- `DirStatus::add` stores paths via `os_bytes::name(first)`: names with non-Unicode bytes on Windows drop silently (`flatten`).
- `from_report` loops over *all* records per directory refresh: O(records) per panel directory, and a repo with 200k untracked files (`--untracked-files=normal` lists untracked dirs as one entry, but `--ignored=matching` can list each ignored file) re-parses a multi-megabyte output on every refresh.
- `GitMark` has five booleans plus `xy` (redundant: both representations of the same state, hence `code()` has two code paths).

### git/run.rs
- `run` spawns up to **four** git processes per refresh (`rev-parse`, `config --show-scope`, possibly two more `config` for old git, then `status`). The filter-config probe (to neutralise `filter.*.clean/process` for security) runs on every panel refresh even though the config rarely changes.
- `capture_status` polls `try_wait` every 5 ms plus a reader thread per command: five wakeups/sec/process isn't free, and a thread per invocation; `wait_timeout`-style blocking would avoid both.
- Output cap 64 MiB held in memory (`Vec<u8>`) before parsing; a monorepo with huge status uses that much per panel.
- `stderr(Stdio::null())`: git errors ("dubious ownership", "not a git repository") are swallowed, so the user sees no git column and no reason (`safe.directory` failures look like "not a repo").
- `LC_ALL=C` and `GIT_TERMINAL_PROMPT=0` set; `core.fsmonitor=false` and `--no-optional-locks` correct for safety. `GIT_OPTIONAL_LOCKS` env is redundant with `--no-optional-locks`.

## core/src/viewer

### viewer/mod.rs (496, at the cap)
- `FileViewer` has 17 fields mixing source, format, mode, scroll (`top`, `left_col`), last-seen geometry (`last_height`, `last_width`), derived screen cache (`screen`, `screen_lossy`), search match (`current`), follow flag and syntax state; `mode` and `wrap` both store wrap (`ViewMode::Text{wrap}` and `self.wrap`), so wrap state lives in two places and `toggle_wrap` in Hex mode flips only the shadow copy.
- `open` reads an 8 KiB head and decides binary by "contains NUL" only: a UTF-8 file with a NUL after 8 KiB is viewed as text; a Latin-1 or CP1251 file is "text" and shows `lossy` marks (the viewer has no encoding switch while the editor has `textenc`).
- `visible()` re-derives rows from the file on every frame (`text_rows` → `row_cells` → `row_bounds` → block reads): block cache of 32×64 KiB hides the I/O, but every frame re-decodes the visible lines and re-layouts them; no row cache.
- `detect` handles BOMs only; UTF-32 BOMs (`FF FE 00 00`) are mis-detected as UTF-16LE.
- `text_rows` and `wrapped_rows` and `hex_rows` repeat the same row-assembly literal (`ViewRow { offset, text, lossy, highlight, styles }`) three times.
- Disk I/O on the UI thread is the design: `visible`, `scroll_*`, `goto_*`, `reload` are synchronous. Search is correctly offloaded (`task.rs`), but `end_pos` (`End` key) in a 10 GB wrapped file computes `sub_count` for many rows synchronously; `goto_percent` in wrap mode likewise.

### viewer/source.rs
- Block cache is a `VecDeque` with linear `position` lookup over 32 entries per byte access (`byte()` is called per UTF-8 adjustment); `Source::read` copies out of blocks into a new `Vec` per call; acceptable at 32 entries but a `HashMap` + LRU or direct mapped cache is simpler.
- `try_clone` shares the file handle, so concurrent `read_at` is safe on unix; on Windows `seek_read` moves the file pointer, so a clone used by a search thread races the UI reads on the shared handle position only for the non-`seek_read` fallback (fallback `not(any(unix, windows))` does `seek` + `read` on a shared handle: a real race, but no supported target uses it).
- `read_at` has three cfg variants; the fallback is dead code for supported targets.

### viewer/lines.rs
- The most intricate file in the viewer: `row_bounds`, `start_at_or_before`, `qualifies`, `adjust`, `find_nl_backward` implement "virtual line wrapping at 64 KiB cap" so a minified 1 GB single-line file stays navigable without a line index. It works, but correctness depends on six interacting invariants (cap boundaries, UTF-8 adjust, UTF-16 surrogates, hard vs soft breaks), described only in the tests. Variable names (`b1`, `b2`, `bk`, `lo`, `hi`) carry no meaning.
- `find_nl_forward`/`find_nl_backward` duplicate the block iteration for `unit == 1` and `unit == 2`: two code paths per direction (four loops).
- `qualifies` calls `find_nl_backward(b - cap, b)` (a backward scan of up to 64 KiB) per candidate boundary; `start_at_or_before` evaluates two candidates: up to ~3 × 64 KiB of scanning per upward scroll step on pathological files.

### viewer/nav.rs
- `scroll_rows` for `n` rows calls `next_pos`/`prev_pos` n times, each of which re-computes `sub_count` (re-decoding the whole logical line and its wrap points) in wrap mode: a PageDown over very long wrapped lines is O(rows × line length). `end_pos` scrolls up `height` times via `prev_pos`, so pressing End costs `height` × `start_at_or_before` + `sub_count`.
- `reload` (follow mode, `tail -f`) is called on watch events; it resets `screen`, recomputes `end_pos` (backward scan) every time the file grows.
- `goto_percent` is by bytes, not lines, which is documented behaviour; `position_percent` and `goto_percent` are not inverse for UTF-16.

### viewer/render.rs
- `decode_utf8` calls `std::str::from_utf8(&bytes[i..])` on the *entire remaining slice* per loop pass, so a line with many invalid bytes re-validates the tail each time: O(n × bad bytes) (bounded by the 64 KiB line cap, ~4 G operations in the worst case, mostly short-circuited at the first error).
- `visible_char` maps C1 controls `0x80..=0x9F` to one glyph (`␦`), losing which one; `Cell` stores `char` + `usize` width + `u64` offset = 24 bytes per displayed character, allocated per row per frame.
- `decode_cells` expands tabs into N separate cells with the same offset (so a 1 MiB-wide tab sequence...): bounded by `col_limit`; for wrap mode `col_limit` is `None`.
- `display_width` returns 1 for width-less controls (`unwrap_or(1)`) and `Cell.width == 0` for combining marks; the `window` function's `base_shown` flag is a subtle state machine for wide characters at the viewport edge.
- `hex_row` is formatted via `write!` per byte; fine.
- `#[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]` papers over a toolchain-version lint split rather than fixing the code.

### viewer/search.rs
- `Needle` encodes the query as `u16` units per encoding and folds only ASCII (`fold_unit`: `A-Z` to `a-z`): case-insensitive search does not match `É`/`é`, `Ä`/`ä` or Cyrillic. Documented? The UI says "case sensitive" toggle only; non-ASCII users get a case-sensitive search labelled case-insensitive.
- `matches_at` recomputes per candidate position by decoding units one at a time via `fmt.unit_at`; there is no `memchr`/first-byte skip, so scanning a 10 GB file costs a per-byte closure chain. Probable throughput is hundreds of MB/s at best versus several GB/s for `memchr::memmem`.
- `find` allocates `buf` once but `resize`s per chunk (zero-fills 1 MiB per chunk); minor.
- The same `char_before`/`char_at` UTF-8 probing is a re-implementation of what `std::str` offers.
- A `SearchHit` for hex searches uses a fake `TextFormat` (Utf8, ds 0): a flag stored in a struct-by-substitution.

### viewer/styled.rs
- `Syntax` is `Off | Skipped(String) | On(Box<Highlighter>)`; `set_syntax` and `syntax_reloaded` re-derive state in a way that has a re-entrancy trick (`self.syntax = Syntax::Off; return self.set_syntax(on, ...)`): state transitions written as recursion.
- Eight `FileViewer` methods exist only to forward to `Highlighter` (`poll_syntax`, `syntax_stats`, `syntax_status`, `row_roles`, `want_rows`): thin pass-through that grows `FileViewer`'s API surface; exposing `&mut Syntax` would be fewer lines.

### viewer/task.rs
- Search is a thread + `mpsc` + atomics; the UI polls `try_recv` each tick. `progress` divides `scanned/total` — for backward searches that wrap, `scanned` can exceed `total`, so it is clamped (`.min`), but the percent then sits at 100% while the second half scans.
- One thread per search with an unbounded count if the user starts searches repeatedly (the previous task is cancelled on drop, so at most one lingers).

### viewer/syntax/mod.rs
- `Highlighter` is an actor: a worker thread, two `mpsc` channels, a generation counter for cancellation, a request/reply enum pair and a UI-side `HashMap`+`VecDeque` cache. It keeps the UI thread free of parsing (right), but the machinery (`generation`, `last_request`, `order`, `cache`, `stats` atomics) is ~300 lines for what could be "parse viewport on demand, cache by row".
- The cache evicts in insertion order, not LRU (`order` is only appended on first insert), so scrolling back over a screen you just left may re-request rows that were evicted while hot.
- `SyntaxStats` (two atomics) exist only for tests and a status line; `MAX_CHECKPOINTS`, `CHECKPOINT_ROWS`, `MAX_CATCHUP`, `RESYNC_BYTES`, `MAX_LINE` are re-exported as `pub` for the tui tests, widening the public API of `farm_core`.
- A `Reply::Plain(String)` after any I/O error ends highlighting for the file for good (no retry).

### viewer/syntax/scopes.rs
- `syntax_set()` loads syntect's default set lazily with `load_defaults_newlines` (~1-2 MB of binary dump to decode, hundreds of ms on first use) **on first call, which is on the UI thread** if first called from `detect` at open. The worker thread calls it first in practice (`run`), so the cost lands off the UI thread.
- `role_for_scope`: a linear prefix table (29 entries) walked per scope; wrapped by `RoleCache` so each scope resolves once. The table is a `const` inside a function: fine.
- `detect` falls back to `find_syntax_by_extension(name)` for dotfiles: a `Makefile` or `Dockerfile` may or may not match depending on syntect's bundle (no TOML/TypeScript in syntect's default bundle: the `TypeScript`/`TOML` gap is a known limitation of the bundled grammars).

### viewer/syntax/worker.rs (334)
- `serve` clones `request.rows` (sort + dedup + a second `HashSet` of the same data), clones `State` (a `ParseState` with an internal stack) per checkpoint and per start: each clone is a deep copy of regex state stacks.
- Checkpoint thinning keeps every other key when exceeding 512 (`step_by(2)`), so after long scrolls the checkpoint spacing becomes uneven; correctness is preserved by `MAX_CATCHUP` re-parse.
- `has_long_rows` refuses highlighting if any of the first 8 rows is over 4 KiB (minified files). A later long row yields empty roles per row (`parse_row` returns `LineRoles::default()`) but *leaves the parser state unchanged*, so a skipped long line that opens a string/comment desynchronises the grammar until the resync window passes.
- Threads and channels: one worker per viewer; closing the viewer drops `requests`, which ends the loop (`recv` errors): ok.

# tui/src

### main.rs
- `check_dir` opens `read_dir` just to test access (reads the first entry) for both panels before anything else, and `App::new` reads them again: double listing at startup.
- Startup order is: parse CLI → check dirs → load config → check TTY → build app. The terminal check comes *after* config discovery, so `farm | cat` first reads and parses config (and prints config diagnostics?) before telling the user stdin must be a terminal.
- `write_cwd_file` writes the cwd with plain `fs::write` (not atomic); a shell wrapper that `cd "$(cat file)"` can read a truncated file if farm is killed mid-write: unlikely but trivial to avoid.
- `FARM_NO_ZOXIDE`, `FARM_THEME`, `FARM_CONFIG`, `FARM_NO_KBD_PROTOCOL` are four environment switches read in four different places (main, runtime, term, config paths) rather than in one settings struct.

### lib.rs
- All 19 modules are `pub`, so the whole TUI is public API of a crate that is only a library for tests/doc generation: `pub mod keymap/ui/app` expose implementation details.

### runtime.rs
- Loop: draw if dirty → `poll(50 ms)` → drain input → job events → watcher → tick → run effects. A `Tick` is sent every iteration (≥ every 50 ms even with no input), so the app does tick work 20×/s while idle; `take_dirty` limits drawing but wakeups never stop (battery / SSH-latency cost for an app that mostly sits idle).
- `Effect::ShowUserScreen` blocks in a nested `event::read()` loop inside `perform`, bypassing the main loop (no job events, no watcher drain, no ticks while the user screen is shown; jobs keep running but events queue up).
- `Effect::Renamed` is an empty match arm: an effect that exists only to be ignored by the runtime (used by the app for undo bookkeeping?). One of the "unnecessary machinery" candidates.
- `perform` handles `RunShell` and `Edit` identically in structure (suspend, run, `after_external`): two copies of resize + `Resumed` + failure reporting.
- `convert` discards `MouseEventKind::Moved` but forwards every drag/scroll; `Resize` events are applied one by one without coalescing (drag-resizing the window yields many layout passes).

### event.rs
- `AppEvent` carries `Instant` in `Mouse` and `Tick`: time is injected for tests (good), but `Instant::now()` is still called in `apply_refresh` and elsewhere inside core.
- `Effect` has 6 variants but two of them (`Edit`, `RunShell`) carry the same `{cmd/path, cwd}` shape and the runtime treats them alike.

### keys.rs
- Five tiny predicates (`plain`, `is_printable`, `ctrl_char`, `alt_char`, `fkey`) duplicate part of what `keymap.rs::chord_of` computes; handlers mix both styles (`keys::ctrl_char(key, 'x')` in some, `keymap` lookup in others), so rebinding does not reach the hardcoded ones.

### term.rs
- Global state via three `static`s (`ENHANCED_KEYS`, `ACTIVE`, `PANIC_HOOK`) so the panic hook and `Drop` can restore the terminal; reasonable, but the hook calls `restore()` and then the *previous* hook, which prints the panic message into the already-restored (normal) screen: correct. There is no `SIGTERM`/`SIGHUP` handler: killing farm with `kill` leaves the terminal in raw mode on the alternate screen.
- `suspend()` restores the terminal but never re-checks the size on resume beyond the caller; `resume()` calls `terminal.clear()` (full repaint).
- `keyboard_probe` is a hand-kept whitelist of TERM names (`xterm-kitty`, `foot`, `alacritty`...) deciding whether to *assume* the kitty protocol; WezTerm, iTerm2, Windows Terminal fall to the `Query` path (which blocks on a terminal reply with a timeout inside crossterm).

### app/mod.rs (575, over the cap)
- **God object**: `App` has 40 fields (two panels, command line, history, nav, screen enum, dialog + queue, tool, jobs, tracker, undo, sizes, git, styles, associations, quick view, doc job/cache, picker, sftp, archives, settings...) and `impl App` is spread over ~30 files; everything can touch everything (`self.dirty = true` is set by hand in dozens of places and `self.panels[i]`, `self.sftp_*`, `self.git` calls are interleaved in `refresh_panel`).
- `Screen` is an enum (Panels/Viewer/Help/Jobs/Find/Editor/Image) **and** `tool: Option<Tool>` is a parallel second modal system, **and** `dialog: Option<Dialog>` plus `prompts` a third; `on_key` has an ad-hoc priority chain (dialog → tool → nav overlay → screen). Three overlapping "what is on top" mechanisms.
- `handle_event` for `Key` always sets `dirty = true` (even for ignored keys), `Tick` is processed every ≤50 ms: `on_tick` runs ~10 pollers (`poll_dir_sizes`, `poll_quick_view`, `poll_document`, `poll_git`, `poll_tool`, `poll_archives`, nav tick, viewer tick...) unconditionally: polling instead of notification; no waker, so the 50 ms loop cannot sleep longer.
- `now` is stored (`self.now`), but `post()` uses `self.now.max(Instant::now())`: two time sources.
- `watched_dirs` uses `dirs.dedup()` on a 2-element vec: only removes adjacent duplicates; fine for two.
- `refresh_panel` swallows nothing but calls `sftp_refresh`, `git.refresh`, `panel.refresh` synchronously: **`PanelState::refresh` reads the directory on the UI thread** for every `DirsChanged` event (a busy build directory triggers a full re-read ~10×/s).
- Paste handling is a 10-line `match` with three mutually dependent `taken` flags.
- Accessors: 28 one-line getters (`pub fn panel`, `size`, `now`, `color_mode`...): API for the `ui/` module, which reads `App` through them; a read-only view struct would be tidier.

### app/dialog.rs (548, over the cap)
- A hand-made widget toolkit (`Form`, `Control::{Label,Text,Check,Choice}`, `Confirm`, `ConflictPrompt`, `ErrorPrompt`, `Menu`, `Message`, `Secret`) where **`Dialog::handle_key` is a 90-line match** that embeds each dialog's key policy. `Form::text(n)`, `checked(n)`, `choice(n)` read controls *by ordinal among controls of the same type*: reordering the form silently changes which value each caller gets (stringly/indexly typed API, easy to break).
- `FormKind` couples the generic dialog layer to every feature (`Tool(ToolForm)`, `Archive(ArchiveForm)`, `Sftp(SftpForm)`): the dialog module depends on the features that use it (dependency inverted).
- `ConfirmKind::TrustHost` and `Dialog::Secret` exist only for SFTP; `ConfirmKind::RunCommand` etc. all handled in `finish_dialog` (one giant match in another file).
- `CONFLICT_BUTTONS`/`ERROR_BUTTONS` are tuple arrays `(&str, char, Answer)` used by index (`CONFLICT_BUTTONS[p.focus].2`): a positional protocol between UI and logic.
- The Menu hotkey lookup does `entries.iter().position(|e| e.key == c.to_lowercase().next())` per key: fine.
- `edit_line` duplicates the command-line editing keys that `panel_keys` also handles.

### app/actions.rs (400)
- `submit_form` is a dispatcher keyed on `FormKind` that then calls `submit_tool_form`, `submit_archive_form`, `submit_sftp_form`: a manual vtable. `finish_dialog` + `confirmed` + `submit_form` form a second dispatch layer; adding a form means editing the enum, the creator, `submit_form`, and the renderer in `ui/dialogs.rs`.
- `confirm_delete` builds two `Confirm` literals with different fields (title, lines, buttons, focus, danger); destructive default focus is Cancel (index 1) for permanent delete: good.
- Delete `bytes` for a cursor directory is `0` ("0 B in files") even though a directory delete removes many files; the summary line is misleading for the commonest case.
- `transfer` has a rename special-case (`same_panel && Move && single source && plain name`) that bypasses jobs and runs `rename_entry` **on the UI thread**; fine for one rename, but on a slow network mount it blocks.
- `resolve_dest` handles `~` and `~/` only (no `$VAR`, no `~user`); the SFTP path is handled elsewhere.
- Duplicate "dialog or queue" pattern in `error_box`; other places write `self.dialog = Some(...)` directly and **overwrite an open dialog** (e.g. `mkdir_dialog`, `find_dialog`, `confirm_quit`): if a job conflict prompt is showing and the user presses F7, the prompt is replaced and the job waits forever on the lost answer (a job stuck "waiting for the conflict answer").

### app/panel_keys.rs
- `panel_key` is a priority soup: pending vim-prefix key, quick-search, command-line editing, empty-line preset, keymap resolve, then hardcoded Alt+char quick search, printable fallback, backspace/delete. The order encodes policy (CLAUDE.md: bare printable keys only act when the command line is empty) but is spread across four sub-branches with `none`/`SHIFT` modifier checks repeated.
- `quick_search_back` is a fourth copy of the lowercase-prefix scan (core `PanelState::quick_search` has one) and lives in the TUI instead of core; both allocate lowercased `Vec<char>` and walk names per keystroke.
- `quick_search_key` clones `self.quick_search` (`text.clone()`) per key.
- `run_command_line` special-cases SFTP commands, `z` commands, then `parse_command`: three parsers in sequence for one line; failures of the first two are silent fall-throughs.
- `edit_cursor(builtin: bool)` checks the cursor entry twice (once to open the built-in editor, again for the external Effect) with two separate `active_panel()` borrows: copy-paste structure.

### app/nav.rs (431)
- Persistence of bookmarks/frecency/history lives in the *app* layer: `NavState::save`, `load`, `keep_copy`, `set_aside`, `free_backup` implement "corrupt file" quarantine; a generic persistence helper in `core::state` would remove ~100 lines from TUI.
- `Drop for NavState` calls `save()` which sends to a `StateWriter` thread (async); on process exit the last write may not finish before exit unless `StateWriter` joins on drop.
- `nav_tick` polls zoxide, tree, menus and persistence every tick (see runtime note).
- `epoch_now()` calls `SystemTime::now()` per visit; `record_visit` marks dirty and updates frecency per directory change, whole-file rewrite once per second at most: ok.
- `with_data_dir` consumes and returns `App` (builder style) while `apply_config` and `enable_zoxide` take `&mut`: three different init styles on the same type.
- `Overlay` and `tree: Option<TreeScreen>` are two separate overlays handled by `nav_key` in sequence: another entry in the modal-overlay zoo (dialog, tool, overlay, tree, quick view).

### app/jobs.rs
- `JobTracker` + `JobView` replicate state the `JobManager` in core already has (active ids, progress): two registries (core `JobManager` and TUI `JobTracker`) that must stay in sync through events; a missed `Finished` leaves a ghost in `active`.
- `finished` stores only jobs with errors (`FINISHED_KEEP = 50`, `Vec::remove(0)`: O(n) eviction) and returns a clone: fine for 50.
- `rate()` samples progress at event arrival time `Instant::now()` in `job_events.rs` rather than the tick time, so rate depends on UI latency; the ETA uses `bytes_total` only (for file-count-only jobs such as delete it is None).
- `format_rate`/`format_duration` formatting helpers live in the app module while `format_size` is elsewhere (three formatters in three places).
- Summaries are built with repeated `push_str(&format!(..))` (allocating) rather than `write!`.

### app/job_events.rs
- `Finished` handler: refreshes both panels synchronously (`refresh_panel(0/1)` re-reads two directories on the UI thread) and clears dir-size cache for every finished job, even a trash job on another host.
- It removes queued prompts for the finished job but not prompts for *other* jobs when this one cancels: fine.
- `Instant::now()` in `Progress` handling instead of `self.now`: second clock.

### app/undo.rs
- Undo is a *job* (`JobSpec::Undo`) with `ConflictPolicy::Skip`, tracked in `self.undoing: HashMap<JobId,(String,usize)>`: tuple value with positional meaning (label, steps); reasonable machinery but a third place that tracks job identity (manager, tracker, undoing).
- Error text distinguishes "cannot undo" vs "incomplete" using `report.undo.len() == steps` (count equality as a proxy for "nothing happened"): fragile if one op yields more than one undo record.
- History is memory-only (lost at exit), documented elsewhere.

### app/dirsizes.rs
- `DirSizes` state is five fields mutated from three methods plus the core `DirSizer`; "batch/label/total/failure" duplicates what a `Job`-like progress would give. `selected_bytes` runs per frame per panel: iterates all entries (`panel.entries().filter(is_dir && is_selected)`): O(n) per render on large dirs (10⁵ entries → each frame) for a status-bar number.
- The sizes computation is the one place where a *single* error discards the whole result (`failure.take()` shown instead of the total).

### app/git.rs
- Spawns a thread per refresh per panel (`farm-git` + inside `git::run` another reader thread + up to 4 git processes): up to 8 threads and ~10 processes per directory change event, plus a 3 s timeout and a 60 s backoff. Cache is `HashMap + VecDeque` insertion-order eviction (third copy of that pattern, after syntax and archives).
- `poll_git` runs on every tick and calls `follow` (cheap compare) for both panels: fine. `again` flag collapses refresh storms: good.

### app/mouse.rs
- Mouse handling returns early for any dialog/overlay/tree and in every screen except Panels and Viewer: the editor, help, jobs, find and image screens ignore the mouse entirely (not even wheel scrolling), although mouse capture is enabled for the whole session, so the terminal's native selection/copy is blocked there too.
- Panel hit-testing recomputes `main_layout` per event (cheap), and `hit_index` duplicates layout math of `ui/panel.rs` (`brief_columns`): the same geometry in two places.
- Double click compares `(panel, index)` and a fixed 400 ms: correct; no drag, no right-click, no click on the function-key bar or menu.

### app/editor.rs (412)
- Editor key handling is hardcoded (`ctrl_char(&key,'s')`, F2 save, F7 find...), **bypassing the keymap** that CLAUDE.md says all shortcuts go through; users cannot rebind them, and `ctrl+r` (redo here) differs from `ctrl+r` (refresh) on panels.
- The clipboard is a `String` field of `App` (`self.clipboard`): copy in the editor never reaches the system clipboard (no OSC 52), and paste-from-terminal works only via bracketed paste; there is no Ctrl+C to the OS.
- `cell_width`/`cells`/`display_col`: a third, TUI-side copy of the grapheme/tab layout logic (viewer has `render::decode_cells`, textedit has its own width logic); tab width constant `TAB = 4` in the editor vs `TAB_WIDTH = 8` in the viewer: the same file looks different in F3 and F4.
- `follow_cursor` computes `display_col` by walking the line from column 0 on every call (O(line length) per frame); fine except for huge single lines (the editor caps? `TextBuffer` limits not visible here).
- `reload_as` loops over all encodings, re-reading and decoding the file for each attempt; on a multi-MB file that is synchronous on the UI thread.
- `editor_key` is a 100-line match with `KeyCode::Char(_) if ctrl_char(..)` guard chains (a smell: matching on `Char(_)` and then testing the character in the guard, 12 times).
- `open_editor` reads and decodes the whole file synchronously on the UI thread (`TextBuffer::open`); size limit is enforced in core, so the freeze is bounded but real.

### app/viewer.rs
- `open_viewer_as(real, shown)` takes two paths and mutates `screen.path` after construction: the "shown vs real" distinction (needed for extracted documents) leaks into every signature. `FOLLOW_INTERVAL` polling (500 ms) instead of using the DirWatcher.
- `viewer_key`: `navigate` takes `&dyn Fn(&mut FileViewer) -> io::Result<()>` closures built per key to share three lines (clear_match, call, report): dynamic dispatch for deduplication.
- Both `f` and `ctrl+f` toggle follow, but `ctrl+f` is the default `fullscreen` shortcut in the panel keymap: in the viewer it means something else.
- The viewer keys are hardcoded, not in the keymap (F2 wrap, F4 hex, F5 syntax, F7 search); Far uses F4 for text/hex toggle: ok. `Left/Right` scroll 1 column; with modifiers 20.

### app/find.rs
- A single thread per search; results accumulate in an unbounded `Vec<PathBuf>`; `poll` receives per match with no batching limit (a search for `*` over `/` can queue millions of messages before the UI drains them, each a `PathBuf` allocation, only bounded by memory).
- `FindScreen` exposes `results`, `cursor`, `scroll` accessors plus `pub scroll` field (mixed).
- `Find` always searches `active_panel().cwd()`: inside an archive or SFTP panel that is a *virtual path*, so find on a remote panel runs `find_in_tree` against a local path that does not exist (shows nothing or an error).
- `jump_to` uses `select_name` then `refresh_panel` then `select_name`: retry pattern for a stale listing.

### app/docview.rs
- One thread per document extraction with no cancel flag; pressing Esc does not stop `pdf-extract` on a large PDF (the job result is dropped later, CPU burned). `std::thread::spawn` (unnamed, panics become `Disconnected` -> "extraction stopped").
- Extracted text is written to a temp file (`doc_cache.store`) and then opened by the file viewer: three hops (extract → temp file → viewer) where a string viewer would do; the temp path is why `open_viewer_as(real, shown)` exists.

### app/imageview.rs
- `folder_images()` scans every entry of the active panel on each image open and each next/previous step (O(n) per step; 100k-entry dirs) and compares by path equality; `position(...).unwrap_or(0)` silently jumps to image 1 if the file is no longer listed.
- `image_picker` caches a `Picker` in `Option<Option<Picker>>` (a double Option to mean "tried and failed"): a tri-state encoded in nested options.
- Mouse and `q`/Space are hardcoded here (`KeyCode::Char('q')` closes the image: a bare printable key action in a screen mode, acceptable since there is no command line).

### app/archive.rs (414)
- Each feature re-implements the same "spawn a named thread + mpsc + cancel flag + poll on tick" actor: here (`Task`/`spawn`/`take_ready`), in `sftp.rs` (second `Task`/`spawn`), `git.rs` (`Job`), `find.rs`, `docview.rs`, `quickview.rs`, `preview.rs`, `tools/task.rs`, `core::viewer::task`, `core::dirsize`. At least eight copies of one primitive (`BackgroundTask<T>` with `poll`, `cancel`, `Drop`).
- `archive_view` on a directory **walks the whole archive subtree synchronously on the UI thread** (`backend.walk(inner)`) to print "N files, size": for a tar.gz this means decompressing the entire archive in `Vfs::backend` before and `walk` after, with no cancel.
- `sync_archive_preview` runs on **every event** (called at the end of `handle_event`) and computes for the cursor entry: reads `read_dir`/`read_dir_cached` synchronously for directories (UI thread) and spawns a materialize thread for files; the file case is guarded by `qv.path()`, the directory case re-runs `backend.read_dir(inner)` on each event until the quick view shows that path.
- `Archives.vfs` is a `Vfs` handle cloned into every job (`vfs.clone()`), so "cache of opened archives" is shared mutable global-ish state (`Vfs::clear()` on Drop).
- Cancelling uses `task.cancel.store(true)` in four places (take then store): the same two lines copied.

### app/archive_forms.rs
- Three dialogs (`extract_dialog`, `pack_dialog`, `submit_archive_form`) repeat the transfer-dialog skeleton (policy `Choice`, "with trailing separator" path prefill via `with_separator`, which also exists as inline code in `transfer_dialog`, `download_dialog` and `insert_panel_path`: **5 copies** of "display path + ensure trailing separator").
- Pack default format list `["zip","tar.gz","tar.zst"]` duplicates `PackFormat::ALL` names in core (`FORMATS` const here, `PackFormat::ALL` below).
- The existence check (`symlink_metadata(&dest).is_ok()`) then job: a TOCTOU between check and `pack` (pack uses no-replace rename, so it is safe, but the error differs).
- Download reuses `JobSpec::Extract` (see sftp_ops): an "extract" job doing download, a naming mismatch hiding that remote reads are handled by the archive extractor.

### app/sftp.rs (448)
- Second copy of the archive actor (`Task`, `Goal`, `spawn`, poll loops) with its own `again: [bool; 2]` refresh coalescing; **both** files implement "cancel on Esc" separately (`cancel_archive_read`, `cancel_sftp`) and the key handler tries each in turn.
- Refresh of a remote panel: `refresh_panel` → `sftp_refresh` → spawn thread → `list_c` → on completion `panel.refresh()` (reads cache). Every watcher event or `Resumed` spawns a thread and a network round trip; the local watcher fires for local dirs only, so remote panels refresh when `refresh_panel` is called (after jobs, on resume): fine.
- `connect_sftp` cancels previous connects for the same panel by retain; a thread for an abandoned connect still runs to completion unless it checks `cancel` (it does inside `rt::call`).
- `ChannelPrompter` (sftp_prompt.rs) blocks the *connection thread* polling a channel every 50 ms until the UI answers: a polling wait instead of `recv()` with a wakeup (cancel flag requires the poll).
- Strings: `is_sftp_text` is called for any path typed into `cd`, so `cd sftp://...` works from the command line only if the line parses; otherwise a remote path is treated like a local one.

### app/sftp_ops.rs (370)
- `sftp_action` is a 55-line match returning refusal strings for every unsupported action (Move, Edit, Attributes, Link, Find, Compare, MultiRename, ArchiveAdd...): a long **list of features that do not work on SFTP**; the refusal table lives away from the feature code, so adding a remote capability requires finding the line here.
- `remote_path` re-implements lexical `..` handling for remote paths (`path.parent().unwrap_or_default()`), another normalizer (fifth).
- `submit_sftp_form` mixes five different operations; `Download` is `JobSpec::Extract`, `Upload` `JobSpec::Upload`, `Mkdir`/`Rename` remote jobs: each has its own validation.
- `connect_url` builds a URL string by concatenation, which `change_dir` then re-parses with `parse_sftp_url`: URL formatted then parsed in the same call.
- Rename on SFTP is `remote_rename_dialog`, but `F6` move between panels is refused: "Moving to or from an SFTP host is not supported; copy, then delete".

### app/sftp_prompt.rs and app/secret.rs
- `is_question` pattern-matches `ConfirmKind::TrustHost` to mean "this dialog is an SFTP question", coupling the generic queue to SFTP.
- `SecretPrompt::push` grows by allocating a new `Zeroizing<String>` and copying, so the old buffer is zeroed on drop: careful, correct (avoids leaving password fragments in a realloc'd buffer). `take()` replaces with a fresh empty string: ok. The password is, however, moved into `Answer::Secret(Zeroizing<String>)` and out via `ask_secret` into a plain `String` (see core/sftp/auth.rs), so the zeroizing guarantee ends there.
- `handle_key` supports Ctrl+U to clear and Backspace; no cursor movement; paste filters control characters.

### app/quickview.rs
- `QuickView` owns its own `Picker` (`Option<Option<Picker>>`) and `DocCache`, duplicating `App.picker` and `App.doc_cache` (two image-protocol probes, two doc caches, one per feature).
- `content_for` calls `dir_summary` (`read_dir` + `metadata` for every entry) **synchronously on the UI thread, at render time** when the cursor lands on a directory: moving the cursor over a 100k-entry folder in quick-view mode stalls every frame it is rendered until the path is cached.
- `open_text` opens a `FileViewer` and starts a highlighter thread per previewed file, dropped when the cursor moves on: a thread spawn per cursor step on text files (the thread parses first rows only).
- `quick_view_target` clones a `PathBuf` per call, called per frame.

### app/preview.rs
- `decode_limited` opens the file twice (`reader(path)` for dimensions, then again to decode) and `image.clone()` per resize request in the worker (`picker.new_protocol(image.clone(), ...)`): a 2048×2048 RGBA clone (16 MB) per terminal resize.
- `IMAGE_EXTENSIONS` by extension only; a PNG named `.dat` goes to the text viewer (hex mode switch required), and a `.jpg` that is text fails with an error screen.
- Limits (128 MiB file, 16384², 32 MP, 512 MiB alloc, 2048 kept) are five constants in one place: good defence against decompression bombs.
- The image worker is a thread with a request channel (`Size`) coalesced by `try_recv`: the same actor pattern as syntax (sixth copy).

### app/help.rs
- `LAYOUT` is a 190-line const table duplicating, in prose, what the keymap holds (`bound(&[A::...], "text")`); the text is hand-synced with behaviour (e.g. "Edit config reloads it", "F5 F7 F8 Shift+F6 on a host", "Viewer: F2 wrap, F4 hex") and several rows describe hardcoded keys that are not in the keymap (Viewer, Editor, SFTP row), so the help text for them cannot reflect rebinding.
- `help_lines` rebuilds the whole `Vec<(String,String)>` on every `help_key` (to compute `max`) and on every render: dozens of allocations per keypress.
- `vim_rows` inserts rows by index into `out` (`out.insert(at + i, ...)` in a loop: O(n²) on ~30 rows, harmless).

### app/options.rs
- A second menu system separate from the dialogs' `Form` (hand-built `(String,String)` rows + `OptionItem` enum + `apply_option` match) where `keep_open` toggling re-creates the menu by value.
- `Options` has `Theme` cycling that rebuilds `Styles::new` (re-resolving the whole theme) per press and does not persist it; `Queue` and `Policy` toggles likewise do not persist (only the config file holds defaults), so the "Options" menu changes are lost on exit without a "save" notion; the menu doesn't say so.
- `jobs_key` rebuilds the id list every key.

### app/configure.rs
- `apply_config` diff-applies a new config by comparing old vs new per field (`first || new.x != old.x`): one `if` per setting; adding a setting means editing this function, `sections.rs`, `template.rs` and the docs.
- A reload happens only after the external editor exits (`reload_pending` + `Resumed`), not on file change: the doc comment in the config template says "reloads when the editor exits": consistent.
- `edit_config` creates the default config with `create_new` + `sync_all` and deletes the file on a write error: careful. `create_default` runs on the UI thread (tiny).
- `show_diagnostics` is capped at `MAX_LISTED = 8` lines; the rest are only visible via `--check-config`.

### app/bindings.rs
- `run_action` is the central 130-line match over `Action` (88 variants): a command pattern where each `Action` variant maps to a method on `App`; every new shortcut touches `keymap.rs` (enum + names), `config/keys.rs` (ACTIONS), `defaults.rs`, `help.rs` and here: five files per action.
- `SwapPanels` swaps the `PanelState`s (cursor, selection included) but does not re-sync `git` slots (they follow by cwd via `poll_git`, ok) and drops the quick view.
- `sftp_action(action) || archive_action(action)` are tried first for every action: two virtual-panel interceptors consulted before the real handler, a cross-cutting concern implemented as "check first" chains (the SFTP refusal table above).

### app/bookmark_menu.rs, drive_menu.rs, jump.rs, tree.rs
- Four overlays implemented four times with the same skeleton: cursor + scroll + `Up/Down/Home/End/PageUp/PageDown` + `Esc/F10` + Enter; each has its own copy of the clamp/saturating-sub cursor code (bookmark_menu 5 lines, drive_menu 20, jump 5, tree 6, plus `dialog` Menu, `options`, `help_key`, `jobs_key`, `find_key`): ten implementations of "list with a cursor". A reusable `ListCursor` would delete ~100 lines.
- Each overlay spawns a thread for a trivial job: `farm-bookmark-check` (is_dir on a few bookmarks), `farm-drives`, `farm-tree`: each with its own channel and `poll`. Bookmark `is_dir` check over network mounts is correctly off-thread, but there is no cancel/timeout: a hung NFS mount leaves a thread blocked forever per menu open (threads accumulate).
- `JumpBox`: every keystroke runs `frecency.query` over all stored entries (a full scoring pass) on the UI thread; zoxide scores are merged per query.
- `tree.rs`: search is the fifth copy of "type-ahead prefix search"; `TreeScreen::load` spawns a thread per expand (many rapid Right keys spawn many threads).
- `drive_menu` hotkeys are `KeyCode::Char(c)` with only CONTROL excluded: Alt+letter picks a drive, intended or not.

### app/tools/mod.rs
- `Tool` enum + `ToolForm` enum + `Command` enum + `COMMANDS` table: four parallel enumerations of the same seven features; each tool's `*_key`/`poll_*` is dispatched by match in `tool_key`/`poll_tool` (the "take the tool out, call, put it back" dance: `self.tool.take()` then `if keep && self.tool.is_none()` restore).
- `local_date` (chrono Local) is used for rename `[Y]`, whereas core's `RenameSource::from_path` uses UTC: two different date semantics for the same token depending on caller.
- `Tool::EditorRename(_) => true` placeholders in both matches show the enum variant has no behaviour of its own (a waiting-state flag).

### app/tools/task.rs
- The eighth+ generic background-task type: `Task<P,T>` (progress + done + cancel + drop-cancel) is exactly the primitive the other modules re-implement by hand; this one is **good and should be the shared one** (move to `farm_core::task` and replace `archive::Task`, `sftp::Task`, `git::Job`, `FindScreen`, `DocJob`, `SearchTask`, bookmark/drives/tree threads).

### app/tools/editor.rs
- Editor-rename writes the names to `$TMPDIR/farm-rename-<pid>-<n>.txt` with mode 0600 and `create_new` (good), runs the external editor, then reads the file on `Resumed`: state machine split across `start_editor_rename` (effect) and `tools_resumed` (continuation), coupled through `self.tool = EditorRename`. If the editor is killed or the user quits during, the temp file is left behind.
- `names_to_text` fails on names with `\n`; the whole operation is refused.

### app/tools/links.rs
- Resolves `~/` itself (third copy of home expansion: `resolve_dest`, here, and `command_line`), refreshes both panels synchronously after link creation (two directory reads).

### app/tools/rename.rs
- `RenameDialog::update()` recomputes the whole plan on **every keystroke** in any field, including `plan_with` → `exists` closure (set lookups, cheap) but also `Transform::new` (regex compile per keystroke) and `sources.len()` × string work; for 10k files each key re-plans all of them on the UI thread. No debounce.
- Counter/Step parse errors set `rule_error` and then plan with an empty name list (`plan_names(&self.sources, Vec::new(), ..)`): `zip` truncates to zero items, so the preview empties on a bad number.
- The existence check closure uses only names present in the *panel listing* (`existing: HashSet<OsString>`): a name that exists on disk but is hidden by the panel filter / hidden-files setting passes the plan, then fails at apply time (rolled back, but surprising); core's `exists_on_disk` (real stat) is not used here.
- `apply` runs in a `Task` thread (good); on completion it refreshes only the active panel and records undo.
- `Effect::Renamed { pairs }` is pushed for the runtime, which ignores it (see runtime.rs).

### app/tools/compare.rs
- `compare` and `sync` both use `Task` (good). `start_compare` compares `panels[0].cwd()` and `panels[1].cwd()`: for archive/remote panels these are virtual paths, so compare reads local `fs` against non-existent paths (error "No such file") instead of saying "not supported" (SFTP refused in `sftp_action`; archives not).
- `selections()` maps differing entries to the *top-level* name only (`top_name`), so Compare with recursion marks the whole subdirectory as selected if anything inside differs: good enough UX but lossy.
- `name_key` is used to fold case for matching entries (third case-folding helper).

### app/tools/checksum.rs
- `navigate` is the *eleventh* list-cursor implementation, but here properly extracted as a function (the only file that did so).
- `submit_checksum_form` copies `files: Vec<(PathBuf, u64)>` into the closure and sums sizes on the UI thread; fine.
- Hashing runs per file serially, with `report(progress)` per chunk building `HashProgress` copies: ok. `Polled::Done(None)` (cancelled) is conflated with "no results".
- `save_checksums` writes via `create_new` + `write_all` (no temp+rename), flagged by CLAUDE.md rule "temp file + no-replace rename"; a crash mid-write leaves a partial checksum file under the final name.
- `Enter` inserts the hex into the command line (`self.command.insert_str(hex)`): clever but undiscoverable.

### app/tools/attrs.rs (420)
- A 12-bit tri-state grid with focus indices as magic constants (`FOCUS_TIME = 12`, `FOCUS_OWNER = 13`, ...) coupling the dialog logic and the renderer in `ui/tools/attrs.rs` through public constants; `BITS`/`Tri` duplicate permission-bit knowledge from `core::attrs`.
- `load()` stats every target on a worker thread (good), but `user_name`/`group_name` resolution per file is not cached.
- `Applying` phase: cancel is `Esc` which cancels the worker, but the recursive walk can already have changed some items ("some items may have changed", honest).
- Windows: `attrs::user_id` only on unix, FOCUS_OWNER/GROUP skipped via `cfg!(unix)` at runtime (compiled in on all targets).

### keymap.rs (474, near the cap)
- Fourth list of the same ~88 actions (after `ACTIONS` in core, `DEFAULT_KEYS` and `help.rs`): the `Action` enum, `NAMES` table (linear search by name *and by value*), `short_label`, plus `bindings.rs` match. `Action::name()` is O(88) and is called from `help` fallbacks; `Action::from_name` re-validates strings that `config` already validated.
- `Keymap::lookup` is a linear scan over ~100 bindings per keypress (and `resolve` may scan twice for shifted chars): negligible but a `HashMap<KeyChord, Action>` is the obvious structure (and `KeyChord` already derives `Hash`).
- `Keymap::new` silently drops default bindings whose names are unknown (`filter_map`), the same silent-failure pattern as `default_bindings()` in core.
- `EMPTY_LINE_FAR`/`EMPTY_LINE_VIM` + `pending: Option<char>` on `Keymap` encode vim's `gg` as mutable state inside the *lookup table object*; `empty_line(&mut self, ...)` mutates the keymap during key handling.
- `fkey_labels` and `short_label` (30-arm match) feed a function-key bar that no longer exists: `layout.rs` sets `keybar = empty` (zero height). If nothing renders it, both are dead code. (grep output above shows remaining references.)
- `pretty` uses `format!("F{n}")` into a `push_str`: allocation per call.

### settings.rs
- `LoadedConfig` just wraps `config::parse` plus path; `DateFormat::new` formats a sample date for **each of 12 months** to find the widest rendering at startup/reload: fine but `format_date` builds `DateTime<Local>` per call and is called per visible row per frame (`DateFormat::format` → chrono `Local` conversion + `write!`): the hottest rendering path allocates a `String` per row per frame (no cache).
- `Highlighter` (file-name colour rules) shares its name with the *syntax* `Highlighter` in core (`textedit_syntax`/`viewer::syntax::Highlighter`) and the third `ANSI` colour table (`ANSI: [Color;16]`) duplicates `config::values::ANSI` names plus `theme.rs` palettes; `apply` does `rules.iter().rev().find(match)` per entry per frame: O(rules × entries) glob matches per frame (each `Mask::matches` is a pattern walk).

### layout.rs
- Layout is clean; `main_layout` keeps a `keybar` field that is always empty (dead field), and `row()` builds zero-height rects in a closure for the tiny-terminal case. `STACK_BELOW_COLUMNS = 80` stacks panels vertically under 80 columns (nice). `brief_columns` allocates a `Vec` per call (per frame per panel and per mouse click).

### style.rs
- `Styles` is a 30-method facade creating a new `Style` per call from `theme` (cheap, `Copy`); one method per UI role; `error()`/`dialog()`/`focus()` partly alias others (`focus() == cursor()`). Fine design; `theme_name`, `theme_index` accessors back the options menu.

### theme.rs (364)
- Seven themes × 16 colour fields hand-typed as `const fn` constructors (~150 lines of hex): data in code; `fkey_*` fields (4 of 16) are used only by the function-key bar that has zero height now (`keybar` rect is always empty), so four theme fields per theme × 7 themes are dead data.
- `Theme::map` lists the 16 fields again (a third time after the struct and each constructor): adding a colour touches ten places. `THEME_NAMES` (array of 7), `preset(index)` match and `index_of` must agree by position.
- `degrade_256` quantises to the 6×6×6 cube only (never uses the 24-step grayscale ramp), so greys such as `0x232323` and `0x2b2b2b` collapse to the same cube entry in 256-colour terminals, erasing the subtle bg/panel_bg/header_bg differences these themes depend on. `degrade_16` is nearest-colour in RGB space with ANSI values for a particular terminal palette.
- `ColorMode::detect` ignores `COLORTERM` values other than truecolor/24bit and treats an unset `TERM` as Basic16; Windows Terminal (`WT_SESSION`) without COLORTERM gets 16 colours.

### syntax_style.rs (372)
- A second 100-line table of hex colours per theme (`truecolor(index)`), plus a `basic(index)` table with a *fall-through `_` arm covering four themes* so darcula, dark-umber, mac-console and claude-dark share one 16-colour palette, plus `role_index`/`git_index` match tables mapping enums to array positions by hand (instead of `as usize` with `#[repr]`), plus `hues(...)` with ten positional `u32` arguments (`#[allow(clippy::too_many_arguments)]`). Colours for one theme live in two files (`theme.rs`, `syntax_style.rs`).
- `fg(c)` replaces any colour equal to `panel_bg` with `text`: a hack to avoid invisible text, signalling palette/background collisions in a degraded mode.
- `Operator` and `Punctuation` roles map to `plain`: two enum variants and their scope table entries produce no style at all.

### text.rs
- Grapheme-aware width/truncate/pad helpers (correct per CLAUDE.md, no byte slicing for layout). `width(s)` segments graphemes each call; `truncate_end` calls `width(s)` and then `take_prefix` (two passes), `pad_right` calls `truncate_end` then `width` again (three passes) for **every cell of every row of every frame**: the render path's dominant cost for long listings.
- `grapheme_width` returns 0 for any grapheme containing a control character, but `sanitize` replaces controls with `?` (width 1) for display: two policies (hidden vs `?`) for control characters depending on the helper.
- `wrap` splits on whitespace only and breaks long words by prefix; `rest = &rest[head.len()..]` is a byte slice at a grapheme boundary (safe since `take_prefix` returns a boundary).

### graphics.rs
- Terminal detection by environment (`TERM`, `TERM_PROGRAM`, `KITTY_WINDOW_ID`, `WEZTERM_EXECUTABLE`...) rather than by querying the terminal: Sixel only for foot/mlterm/contour, Konsole and tmux/screen forced to half-blocks; `Auto` also requires `cell_size()` (from `window_size` pixel dimensions) to be known, otherwise half-blocks.
- `#[allow(deprecated)]` on `Picker::from_fontsize`: depends on a deprecated API of ratatui-image (will break on upgrade).
- `DEFAULT_CELL = (10, 20)` used when pixel size is unknown (Windows).

### shell.rs
- `quote` for unix wraps in single quotes and rewrites `\` as `'\\'` (valid but unusual); an alphanumeric allow-list is used with `is_alphanumeric` (Unicode letters count as safe: fine).
- `editor_command` runs the editor through `/bin/sh -c "$EDITOR \"$1\""` so editors with arguments (`code -w`) work; `cmd.current_dir(cwd)`.
- `shell_command` uses `$SHELL -c line`: for fish/nushell users a POSIX command line like `a && b` may fail (fish accepts `&&` now, nushell does not).
- `open_with_command` spawns `xdg-open` and drops the child without waiting: zombie children accumulate until farm exits (no `wait`).

### ui/mod.rs
- `render` is a clean dispatcher, but it takes `&mut App` and mutates during draw: `app.sync_scroll()`, `tree_view_mut`, `quick_view_mut`, `nav::render(.., &mut Overlay ..)` (`follow(&mut menu.scroll ..)`), `jump.scroll`. Rendering with side effects on state means a render pass can change what the next input does; scroll belongs in the update step.
- `render_panels` still computes `app.keymap().fkey_labels()` (allocation of 12 labels, 88-entry scans ×12 per frame) and draws `bars::keybar` into a zero-height rect every frame: dead work.
- Whole-screen `fill(area)` resets every cell each frame, then redraws; ratatui diffing then compares unchanged cells. `graphics` flag computed from `dialog().is_none()` etc. is passed down as a bare `bool` through three layers.

### ui/panel.rs (423)
- Per row per frame: `cell_text` → `date.format()` (chrono `Local` conversion, `String`), `format_mode`, `sized_text`, three `pad_right`s (each `truncate_end` + width recomputation), the `cells` `Vec<(String, Style)>`, `fit_columns` allocating `Vec` per frame, `rows.app.dir_size(entry)` (hash lookup per row), `git.mark` (lookup per row), highlight rules scan, `is_recently_changed` lookups. Fine for 50 rows, but all of it repeats on every 50 ms tick that sets `dirty`.
- Blank filler rows allocate `" ".repeat(w)` per column per row; `draw_row` closure takes `Vec` by value.
- Column headers hardcode English (`"Gi"`, `"Perm"`), `<UP>`/`<DIR>`/`<LINK>` constants; `format_time` wrapper duplicates `format_date(DEFAULT_DATE_FORMAT)` used by other screens (find results, jobs) instead of the configured `DateFormat`: those screens ignore the user's date_format setting.
- `RowStyle` carries `app: &App` only to read `dir_size` and `sizes_computing`: a hidden whole-app dependency in a "style" struct.
- Brief mode ignores size/date columns by design; header hardcoded "Name".
- `quick_search_box` converts `(label.len() + col) as u16` with plain `as`.

### ui/draw.rs
- Primitives: `fill` resets and styles cell by cell via `cell_mut(Position)`; `put` calls `sanitize` (scan + maybe allocate) on every string, then `set_stringn`; `frame` repeats `"═".repeat`, single `put` per border cell for side borders (2×height `put` calls with sanitize each). Double-line box drawing characters are fixed (no ASCII fallback for terminals/locales without box-drawing).
- `hotkey_spans` allocates three `String`s per button per frame; `button_rows` allocates `Vec<Vec<Span>>`; `lines_in` builds `vec![None; lines.len()]` per frame: for a 100k-line list (help, jobs log) allocation is O(total lines) each frame instead of O(visible).

### ui/bars.rs
- `status` formats `"{}  ·  {j}"` strings each frame; `command_line` rebuilds the prompt with `truncate_start(place...)`, where `place` is `panel.location().to_string()` (allocation). `keybar` is dead (zero rect); `n = labels.len() as u16`.
- Command-line cursor column math mixes `usize`/`u16` casts (`rect.x as usize + prompt_w + col`).

### ui/nav.rs (292)
- Three overlays (bookmarks, jump, drives) each implement their own box/list/hint rendering with near-identical code: `open_box`, `follow`, label/prefix building, hint line, `pad_right` per row: the "list with cursor" duplication on the render side; `follow` mutates `menu.scroll` during drawing. Hints are hardcoded strings that do not follow rebinding (`Alt+F1/F2`, `F4 label`, `Ins add`, `Del remove`).
- `bookmarks_menu`: `menu.is_missing(&b.path)` (cached set), `b.path.display().to_string()` per row per frame.

### ui/dialogs.rs (339)
- `Body` is rebuilt (all lines allocated as owned `Line<'static>` with cloned `String`s) on every frame for every dialog; 7 builder functions share one pattern but `with_buttons` takes 7 positional args.
- Hints/labels hardcoded English: `"Enter OK · Esc Cancel · Tab next field · Space change"`, `"not stored or logged"` (a promise made in UI text, not enforced anywhere).
- Form `Choice` renders `< value >` with focus only on the value; `Check`/`Choice` read by ordinal elsewhere. Conflict dialog uses `format_time` (default date format, ignoring the user's setting) and `format!("{what:<10}…")` (byte width-based padding via `{:<10}` counts chars, not display width: misaligned for wide characters).
- `body.lines.len() as u16 + 2`: unchecked cast; a message with >65k lines would wrap. `fit()` picks max line width ≥ 32.
- `secret`: `"•".repeat(s.len())` — `s.len()` is the byte length of the secret, so non-ASCII passwords display more bullets than characters (leaks byte length rather than character count, trivial).

### ui/screens.rs (208)
- `jobs` builds a `Vec<(String,bool,bool)>` of every line (active jobs, failed jobs with every error path, undo history) each frame, then displays `visible` of them: O(all errors) per frame; with a 100k-error failed job this is 100k `format!`s per 50 ms tick while the screen is open.
- Scroll-to-cursor assumes exactly 2 lines per job (`cursor * 2`), duplicated knowledge of `job_lines`.
- `find` results screen mutates `screen.scroll` in render (same render-mutates-state pattern), shows `relative(root, path).display().to_string()` (allocations per row), and has no size/date columns; keys hint is in the title bar and can be truncated on narrow terminals.
- `progress_bar` re-exported publicly and used by jobs and dialogs: ASCII `#`/`-` bar while the rest of UI uses box-drawing.
- `help` is just a two-column list with fixed 34-column key width.

### ui/viewer.rs (173)
- `runs()` calls `style_at(i)` for every *char* of every row: `row.highlight.contains(&i)` (linear/range check) plus `partition_point` binary search on styles for each char: O(chars × log styles) per row per frame; a nicer approach is to walk the style ranges once.
- `ViewRow.text` slicing by byte offsets from `char_indices` (safe), `put` sanitizes each run.
- The bottom bar of the viewer is still drawn through `keybar(...)` with 12 hand-ordered labels (`["", wrap, "Quit", hex, syntax, "", "Search", ...]`): the Far-style F-key bar that the user asked to drop ("drop line with 1Help, 2Menu") remains inside the viewer; labels are hardcoded and don't follow the (also hardcoded) viewer keys.
- `encoding_name` is a local duplicate of the encoding display names that editor/ui also keep.
- Status line composition builds several intermediate `String`s per frame.

### ui/editor.rs
- Draws per cell: for every visible cell `cells(line, left, cols)` then `role_at(row_runs, byte)` (search per cell) and `selection` tuple compares, `buf.cell_mut` + `set_symbol(&cell.text)` (cell.text is a `String`/`CompactString` clone per cell). 200×60 cells = 12k allocations/frame while editing.
- Mutates state in render (`follow_cursor`, `take_dirty_from`, `highlighter.invalidate`, `highlighter.rows`): syntax highlighting is driven by the draw call, so highlight cost lands in the frame.
- Hint text `"F2 Save  F7 Find  Esc Quit"` is hardcoded (editor keys bypass the keymap, see app/editor.rs); the status line is assembled as in the viewer (third copy of the "title left / info right" status composition).
- Selection background reuses `styles.cursor()` (the panel cursor style), so selection looks identical to cursor-row highlighting.

### ui/preview.rs
- Quick-view and image screens: `degrade_cells` walks every cell of the image area for 256/16-colour terminals on each frame (O(area) with `degrade_256/16` per cell, the 16-colour path does a 16-way min per cell, twice per cell) – images re-render every frame because `Image::new(protocol).render` is called per draw; no caching of the degraded result.
- `qv.content_for(target)` (called in render) may kick off background work/decisions from the draw pass.
- Captions hardcoded; `protocol_name` is yet another enum→string table.

### ui/tree.rs
- Own scroll-follow logic (fourth copy of "keep cursor in view", the fifth being `nav::follow`, `screens::find`, `tools/lists::rows`), writes `screen.scroll` back during render; `"  ".repeat(depth)` and `p.display().to_string()` per row/frame.

### ui/tools/{mod,lists,rename,attrs}.rs
- `mod.rs` hosts the real shared widgets (`boxed`, `busy`, `line_at`, `control`), while `ui/dialogs.rs::form` implements form-control rendering *again* differently (`Control` drawn in two places with different layouts: `< value >` vs `label <value>` and different cursor math), so a new control type must be added in both.
- `lists.rs` builds `Vec<(String, Style)>` for **all** items every frame before `rows` shows the visible slice (sync with 100k items → 100k `format!`s per frame; checksum/verify lists the same). `action_label`/`status_label` hardcode widths with trailing spaces (`"newer right"` vs `"only left  "`) to align, and `pad_right(.., 11)` is applied on top.
- `rename.rs` keeps `WIDE_ROWS: [&[usize]; 4]` as ordinal indices into the rule form: the render layout is coupled to the order in which `rule_fields()` builds controls; reordering one breaks the other silently.
- `attrs.rs` hardcodes `height = 11 + owner_rows + has_dirs` and row accounting by hand; `bits[i]`/`9 + k` magic numbers duplicating `BITS`; `cfg!(unix)` branches compiled everywhere; hint `"[?] mixed: left as is unless changed"`.
- Every tool renders its key hints as fixed English strings; none of them reads the keymap.

### cli.rs (288)
- Hand-rolled argument parser plus an `OPTIONS` table plus the `USAGE` string: three descriptions of the same options (USAGE text, `OPTIONS` for completions/man, the `match` in `parse`); `FARM_UPDATE_DOCS` test keeps them consistent but only after the fact. `parse` uses `to_string_lossy` for the option name (non-UTF-8 argument becomes a path only if it does not start with `-`, fine). `Shell::from_name` is a second string→enum table. `--theme` accepts any string (validated later), `-h`/`-V` only as separate args (no combined flags, no `-hV`). `--` handled.
- `Action` enum name clashes with `keymap::Action` (two public `Action` types in one crate).

### completions.rs
- Generates bash/zsh/fish scripts from `OPTIONS` (good: single source) with hand-escaping per shell; bash completion covers `-d` only for positionals and `compgen -f` for files; only quoting needed for zsh help (`[`, `]`, `:`). Quoting of theme names assumes no spaces.

### manpage.rs (297)
- Man page is generated from `OPTIONS`, `ENVIRONMENT`, and `help_lines(&Keymap::default())`, but the `HEAD` has a hard-coded date `"December 2026"` and the `TAIL` text (config locations, files, exit codes) is prose that can drift from `config::locate`; `man_page()` splits `TAIL` at `.SH FILES` with `split`/`split_once` string surgery to insert ENVIRONMENT in the middle (brittle). `roff` escapes `-` as `\-` everywhere including words (correct for man, ugly in non-man contexts). `option_text(o)` has a `match o.long` string table that duplicates `OptionSpec.help` with longer text (two help strings per option).
- Generated documentation lives in the repo (`doc/farm.1`, `doc/completions`) and is checked by a test with an env flag to regenerate: fine.

### placeholders.rs
- Only the template expander (small, well-tested; tests inline). `expand` allocates per placeholder, linear scans over 7 patterns per `{`. `{files}` uses `targets` (selection) while `{file}` uses the cursor; `{ext}` is unquoted-by-`part` but goes through `quote` so empty becomes `''`. `PLACEHOLDERS` + `Placeholder` enum + `value()` match = three parallel lists. Not-UTF-8 paths are refused with an error (cannot run a command on a file named with invalid bytes — a real limitation for Linux).
- Contains `unwrap` only in the `#[cfg(test)]` module (as noted).

### testkit/src/lib.rs, fs.rs
- In-process russh SFTP server for tests (`TestServer`), with `expect("...")`/`unwrap` for key generation and file writes (fine: dev-only crate, but the CLAUDE.md "no unwrap outside tests" rule technically has no carve-out for `testkit`, a library crate). `Options` and `Controls` expose fault injection (`stall`, `stall_lists`, `race_create`, `io_delay`, `clobbering_rename`, `hardlink`, `posix_rename`): good coverage hooks. `fs.rs` implements the SFTP file system by hand over a temp dir: one more place where SFTP semantics are re-implemented and could drift from real OpenSSH (e.g. rename-overwrite, `fsync@openssh.com`, `limits@openssh.com` extension behaviour), so tests pass against a server that is more permissive/strict than OpenSSH in unknown ways; no real-sshd integration test exists (CI-only candidate).

# Tests

Method note: all 106 test files were inventoried (line count, test count, test names, sleeps, tests with no assertion) and the suspicious ones were opened and read; the bodies of the other ~700 tests were **not** read line by line. Findings below are per file where something specific was found, grouped otherwise.

## Always-positive / weak tests
- `tui/tests/thm001_theme.rs::all_seven_presets_construct_without_panicking`: calls seven `const fn` constructors and discards results; it cannot fail (const fns with literals). Delete. `dark_umber_matches_the_mockup_accent`, `darcula_…`, `claude_light_and_dark_share_the_same_accent`: assert hex constants equal the same hex constants copied from `theme.rs` (tautologies; they only pin data, and break on any palette tweak without detecting a bug).
- `tui/tests/p6_previews.rs::quick_view_highlights_text` and `small_sizes_with_previews_and_git`: no `assert` (rely on `render_until` panicking on timeout / not panicking); the first loops up to a timeout, so a failure takes the whole wait.
- `tui/tests/docs.rs::{man_page_is_current,completion_scripts_are_current}` and `core/tests/docs.rs`: compare generated text to committed files — useful as a freshness check but they pass vacuously when `FARM_UPDATE_DOCS=1` is set in the environment (they rewrite instead of compare).
- Property/fuzz "never panics" tests with no oracle: `core/tests/adv_config.rs` (4 tests, all "never panic"), `adv_glob::arbitrary_mask_text_never_panics`, `adv_delete_race::swaps_at_every_level_never_escape_the_tree` (asserts exist inside helpers, fine), `adv_viewer::degenerate_files_never_panic`, `tui/tests/adv_fuzz_keys.rs` (one test: random key input never panics and renders). They find crashes only; they say nothing about correct behaviour.
- `core/tests/adv_watch.rs`: the test-name scan found two tests whose names did not parse (async/attribute forms) and sleep twice; timing-based watcher tests are inherently flaky on loaded CI.

## Slow or wall-clock-dependent tests
- `core/tests/watch_dirwatcher.rs`: 10 sleeps in 10 tests, each waiting on real inotify/FSEvents/ReadDirectoryChanges delivery (debounce tests deliberately wait for the debounce window).
- `core/tests/adv_jobs.rs` (615 lines, 14 tests): random tree copy/move, 5 GiB sparse file, deep tree overflow tests; `viewer_large.rs` (5 GiB sparse file), `adv_viewer.rs` brute-force oracles over many offsets, `panel_scale.rs` (100k-entry listings; the `…_within_a_second` twins are `#[ignore]`d so the default run only checks the loose SLACK variant, which duplicates the body of the budget test through a shared helper: fine but doubles the file's tests).
- `core/tests/sftp_connect.rs`, `adv_sftp.rs`, `sftp_jobs.rs`, `tui/tests/sftp.rs`: each starts an in-process SSH server with Ed25519 key generation per test (key gen + handshake dominate); several tests use stalls/timeouts (`stalled_server_times_out…`, `esc_cancels_a_slow_listing`, `view_copy_is_cancellable_while_a_read_stalls`) that wait out real timers.
- `tui/tests/p6_previews.rs` (549 lines, 5 sleeps): `render_until` polling loops with sleeps; `viewer_frames_stay_fast_on_a_big_file` asserts a wall-clock bound (flaky on a busy runner).
- `tui/tests/pty_smoke.rs` + `support/pty_drive.py`: spawns the real binary through a Python PTY driver; the only end-to-end test; skipped silently if `python3` is missing (check the file: it must not report a false pass).
- `core/tests/p6_syntax.rs` (3 sleeps), `dirsize.rs` (2), `viewer_search_task.rs` (2), `jobs_queue.rs` (1), `tui/tests/{archives,dirsizes,find,p4_panelize,render,tools_rename,viewer}.rs` (1–2 each): polling sleeps instead of event-driven waits.

## Stale or redundant tests
- `tui/tests/viewer.rs::status_line_text_and_keybar` still asserts on the viewer's F-key bar (1Help 2Menu style) the user asked to drop; the same for `render.rs` tests that assume a keybar row (`layout.rs` now gives it height 0 while `ui/viewer.rs` still draws one): the test and the UI both preserve a feature the product decision removed.
- Duplicates by topic split across crates and prefixes: `core/tests/undo.rs`+`undo_trash_job.rs`+`adv_undo.rs`+`tui/tests/undo.rs`; `dirsize.rs` vs `tui/tests/dirsizes.rs`; `cfg001_config.rs`+`adv_config.rs`+`keymap_config.rs`+`tui/tests/cfg002_config.rs`+`cfg003_cli.rs`; `jobs_delete_race.rs` vs `adv_delete_race.rs` (the same test name `swaps_a_directory_for_a_symlink_never_escapes_the_tree` / `swaps_at_every_level_never_escape_the_tree`); `core/tests/docs.rs` vs `tui/tests/docs.rs` (different docs, same file name); `p4_compare.rs` sync tests vs `adv_sync.rs` vs `tui/tests/tools_ops.rs` sync tests; `srch001_find.rs` vs `adv_find.rs` vs `tui/tests/find.rs`.
- `jobs_trash_env.rs` and `undo_trash_job.rs` are one-test files (and `tui/tests/trash.rs`, `adv_state.rs` two): file-per-test overhead (each file is a separate test binary to link; ~100 binaries → slow `cargo test` link phase).
- `tui/tests/ci_config.rs` greps `.github/workflows/*.yml` and `Cargo.toml` for strings: tests of configuration text, not behaviour; they go stale when CI changes and say nothing about whether CI passes (GitHub CI results for macOS/Windows have never been observed in this repo).
- `adv_*` vs `p4_*` vs `p6_*` vs `pnl00N`/`vwr001_002`/`auto001`/`cfg001`/`ops001`/`srch001`/`thm001`: names encode project phases/ticket numbers (phase 4, 6, 7; requirement ids) that no longer mean anything to a reader.

## Unorganized
- 106 flat files in two `tests/` dirs with four naming schemes (phase `p4_`/`p6_`/`p7_`, requirement id `pnl002_`, adversarial `adv_`, topic). Feature areas (undo, sftp, viewer, config, jobs, rename, compare, find) each live in 4–8 files with different prefixes. A tree by area (`tests/jobs/{copy,move,delete,queue,undo}.rs` with one `main.rs` per area) would cut binaries from ~106 to ~12.
- Shared helpers: `core/tests/jobs_common/mod.rs` (129), `vfs_common/mod.rs` (182), `tui/tests/common/mod.rs` (150): each includes helper functions that other test files re-define locally (`write`, `tree`, `wait_until`, `drain`, `render_text`) — look for `fn write(`/`fn wait` duplicates across files.
- `.proptest-regressions` files sit inside `core/tests/` for three files (`adv_jobs`, `adv_panel`, `adv_viewer`): fine, but proptest persistence for the other `adv_*` property tests (`adv_config`, `adv_glob`) is absent.

## Unimportant tests
- `tui/tests/thm001_theme.rs` (8 tests; see above), `core/tests/entry_reading.rs::extension_rules` / `p4_rename.rs::extension_rules` (same name in two files), `pnl002_view_modes.rs::column_sets_per_mode` (pins a table), `p4_attrs_links.rs::mode_change_math` and `relative_paths` (arithmetic on helpers), `keymap_config.rs::every_default_chord_is_writable_in_the_config` (guards a data table, valuable), `tui/tests/cfg003_cli.rs::readme_shows_the_current_default_config` (README text test).

## Important parts without tests (concrete)
- Editor (`tui/src/app/editor.rs`, 15 tests in `editor.rs`): no test for save failure (read-only dir, disk full), external modification between open and save, or saving while another job writes the same file; `textedit.rs` save temp-file permission window not tested (finding: 0600 files briefly world-readable).
- `core/src/vfs/sftp/backend.rs` sync-trait path (`NEVER` cancel flag, 30 s timeout) has no test that asserts the UI stays responsive during a stalled `Backend::stat`.
- `jobs/transfer.rs` cross-device move: no test that data is fsynced before the source is deleted (cannot be tested easily; a crash-consistency test is missing altogether).
- `term.rs` SIGTERM/SIGHUP/SIGTSTP behaviour (terminal left in raw mode) and Windows console paths: only the PTY smoke test covers the guard, and only for the clean-quit path; `tui/src/runtime.rs` event loop timing/resize/paste are exercised only through `App::handle_event`, never through the real loop.
- `shell.rs::open_with_system` (zombie children), `graphics.rs::protocol_from_env` (table of env vars: covered by inline tests only for a few terminals), `completions.rs` shell scripts are never executed in bash/zsh/fish (only compared with a committed copy).
- `ui/*` rendering performance and correctness for wide/combining characters across all screens: `render.rs` covers panels and "every dialog at tiny sizes" but not tools (`ui/tools/lists.rs` with long names), help, jobs screen with thousands of errors, or the image screen.
- Archive backends: 7z/rar via external tools (`vfs/external.rs`, pipe deadlock risk) — tests skip unless the tool is installed, so CI on a clean runner does not exercise them.
- `config::defaults` chord reachability on legacy terminals is only warned about, never tested end-to-end through a real terminal.
- Windows-only code (`platform.rs` ShellExecute, drives, verbatim paths) is compiled by clippy in CI but never executed by tests locally; results of the Windows CI job have never been seen.
