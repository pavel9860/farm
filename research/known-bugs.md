# Known Bugs — Research Notes

Source: `raw.githubusercontent.com/FarGroup/FarManager/master/far/changelog`
(primary, maintainer-authored, 2023–2026 entries) + GitHub issues (secondary,
via web search — the direct API pull was blocked by a persistently exhausted
shared-IP rate limit on `api.github.com`, documented in CLAUDE.md).

## Recurring categories (highest signal — these are patterns, not one-offs)

**Fullwidth/CJK character-width rendering.** Recurs across dozens of builds
from Feb–May 2026 ("continue fullwidth-aware rendering" appears repeatedly:
builds 6629, 6630, 6636, 6645, 6646, 6651, 6652, 6653, and more). This is
Far's single longest-running unresolved rendering category in its real
history. Direct implication: PNL-002/THM-001 rendering must be
property-tested against wide/combining/zero-width unicode explicitly, not
spot-checked — this category alone has consumed months of upstream effort.

**Exception/crash-handling robustness.** "Exception handling improvements"
recurs as its own changelog line dozens of times across the entire history,
never a one-time fix. Implication: this is not a fixable-once category —
budget for it as ongoing, and lean on Rust's `Result`-based error handling
(no `unwrap()` outside tests, per CLAUDE.md) specifically because this
upstream project's own history shows a GC/exception-based language never
fully closes this category.

**Crashes triggered by untrusted/external input.** Malformed config
(gh-901: farconfig crash; malformed farmenu.ini crash), malformed plugin
output (crash on incorrect data from plugin; crash on plugin panels with
"funny" names), network-sourced data (crash opening a small file from
network share in Editor). Implication: every parser touching config,
plugin output, or network response needs fuzz coverage, not just the
archive/format parsers already called out in the spec.

## Specific, concrete bugs (map directly to spec requirements)

| Bug | Build/issue | Requirement affected | Note |
|---|---|---|---|
| Copy didn't preserve timestamps on pre-existing destination directories | gh-1059, build 6640 (2026-01-31) | OPS-001 | Fixed only 6 months ago upstream — explicit edge case, add to OPS-001 acceptance criteria |
| Infinite loop searching forward with regex + whole-words enabled | build 6556 (2025-09-17) | SRCH-001 | Regex+whole-word combination needs an explicit fuzz/property test |
| Reverse search (Shift+F7) direction semantics — confusing enough to be both "fixed" (build 6114, 2023, changed to absolute directions) and independently reported broken again (issue #743, Nov 2023) | 6114, #743 | VWR-002 | Search-direction UX is empirically fragile across two independent reports — needs explicit, unambiguous direction indicator in UI, not just correct logic |
| Crash on window resize while Help is open | gh-1049, build 6602 (2025-11-27) | PLT-001/general | Resize-during-modal is a real crash class — test resize under every overlay state |
| Editor undo bug traced back to the 1997 v1.50 beta, fixed only in build 6219 (2023) | gh-752 | EDT-004 | A single undo edge case survived ~26 years unfixed — undo/redo needs real property tests from day one, not "seems to work" manual checks |
| Divide-by-zero crash in Alt+F7 search on a specific binary file | build ~6069 area (0004000) | SRCH-001/VWR-002 | Guard all division in search/pagination math; property-test against binary/malformed content |
| Build 6613 made the profile directory read-only under certain conditions (regression), fixed as gh-1070 | 6613→6642 | Platform/config | A "fix" itself caused a regression — reinforces: config/profile-path handling needs its own test suite, not incidental coverage |
| Crash on b6649, fixed next build (gh-1078) | 6649→6650 | general | Even the upstream team ships same-week regressions — traceability (spec §0.5) exists specifically to catch this class before release, not after |

## What this changes in the spec (already applied in tool-specification-v0.1.md)

- OPS-001 should explicitly cover the pre-existing-destination-directory
  timestamp case (gh-1059).
- SRCH-001 needs a non-goal/test note: regex + whole-word combination and
  binary/malformed content are explicit fuzz targets, not incidental.
- PLT-003 (graceful degrade) should explicitly include malformed local
  config files as a case, not just missing engines/codecs.

## far2l build/runtime findings (this session, real not simulated)

- Cloned `elfmz/far2l` (2194★, HEAD `bcfe026`, pushed 2026-07-12).
- Declared deps (`dependencies.txt`) installed cleanly via apt; cmake
  configured clean (only optional WebDAV/MTP plugins skipped — libneon,
  libusb not installed, non-blocking).
- Built the core `far2l` target from source successfully: 4.8MB binary,
  `FAR2L Version: 2.8.0-2026-07-12-bcfe026-beta` — confirms the binary
  matches the exact cloned commit.
- Runs headless for `--help`/`--version`. Full interactive UI needs a
  display: confirmed clean startup and a full run duration with no crash
  under `xvfb-run` against real synthetic test directories (two separate
  runs). Does not by itself constitute the "profile of speed for all
  operations" originally asked for — that needs scripted keystroke
  automation (`xdotool`) driving copy/move/search through the actual UI,
  which is a distinct, not-yet-attempted piece of work, flagged in PLAN.md.
- Single CPU core in this sandbox; backgrounding a build across separate
  tool calls does not survive (process was gone on the next check even
  though the filesystem persisted) — builds must run synchronously,
  time-boxed, and resumed from `make`'s object cache across calls.
