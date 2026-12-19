//! The F1 key list, generated from the keymap in effect.

use super::App;
use crate::keymap::{Action, EMPTY_LINE_VIM, Keymap, pretty};
use farm_core::config::{Key, KeyChord, KeymapPreset, terminal_limit};

/// One line of the help layout.
enum Row {
    /// A section heading.
    Section(&'static str),
    /// Keys that are not in the keymap, and what they do.
    Fixed(&'static str, &'static str),
    /// The keys bound to these actions, after `extra` fixed keys. The row
    /// is left out when no key at all is shown.
    Bound {
        extra: &'static str,
        actions: &'static [Action],
        what: &'static str,
    },
}

const fn bound(actions: &'static [Action], what: &'static str) -> Row {
    Row::Bound {
        extra: "",
        actions,
        what,
    }
}

use Action as A;

const LAYOUT: &[Row] = &[
    Row::Section("Panels"),
    bound(&[A::SwitchPanel], "Switch panel"),
    bound(
        &[
            A::CursorUp,
            A::CursorDown,
            A::PageUp,
            A::PageDown,
            A::CursorHome,
            A::CursorEnd,
        ],
        "Move the cursor",
    ),
    bound(
        &[A::CursorLeft, A::CursorRight],
        "Previous / next column (Brief view)",
    ),
    bound(&[A::Open], "Enter directory / open file"),
    Row::Fixed("Enter (command line has text)", "Run the command line"),
    bound(
        &[A::GoParent, A::EnterDir],
        "Parent directory / enter directory",
    ),
    bound(&[A::GoRoot], "Root directory"),
    Row::Bound {
        extra: "Alt+letter",
        actions: &[A::QuickSearch],
        what: "Quick search (Down/Up or Ctrl+Enter: next/previous)",
    },
    bound(&[A::Refresh], "Re-read both panels"),
    bound(&[A::SwapPanels], "Swap panels"),
    bound(&[A::ToggleInactive], "Hide / show the inactive panel"),
    bound(&[A::Fullscreen], "Full screen: active panel, no bars"),
    bound(&[A::QuickView], "Quick view in the inactive panel"),
    bound(
        &[A::UserScreen],
        "Show the terminal output (any key returns)",
    ),
    bound(&[A::ToggleHidden], "Show / hide hidden files"),
    bound(
        &[A::ViewBrief, A::ViewFull, A::ViewWide, A::ViewDetailed],
        "Brief / Full / Wide / Detailed view",
    ),
    bound(
        &[
            A::SortName,
            A::SortExtension,
            A::SortModified,
            A::SortSize,
            A::Unsorted,
        ],
        "Sort by name / extension / time / size / unsorted",
    ),
    Row::Section("Selection"),
    bound(&[A::Select], "Toggle selection and move down"),
    bound(&[A::SelectUp], "Toggle selection and move up"),
    Row::Bound {
        extra: "Gray +  Gray -",
        actions: &[A::SelectMask, A::DeselectMask],
        what: "Select / deselect by mask",
    },
    Row::Bound {
        extra: "Gray *",
        actions: &[A::InvertSelection],
        what: "Invert selection",
    },
    Row::Section("Command line"),
    bound(&[A::InsertName], "Insert the cursor file name"),
    bound(&[A::InsertLeftPath], "Insert the left panel path"),
    bound(&[A::InsertRightPath], "Insert the right panel path"),
    bound(&[A::HistoryPrev, A::HistoryNext], "Previous / next command"),
    bound(&[A::DeleteWord], "Delete the previous word"),
    bound(&[A::Cancel], "Clear the command line / stop folder sizes"),
    bound(&[A::CommandHistory], "Command history"),
    bound(
        &[A::FolderHistory],
        "Folder history (both panels, kept across sessions)",
    ),
    Row::Fixed(
        "z words  zi",
        "Jump to the best frecency match / open the jump box",
    ),
    Row::Section("Navigation"),
    bound(
        &[A::Jump],
        "Jump box: type words, Enter jumps to the best-ranked folder",
    ),
    bound(
        &[A::Bookmarks],
        "Bookmarks: Enter or 0-9 go, Ins add, Del remove, F4 label",
    ),
    bound(
        &[
            A::SetBookmark(0),
            A::SetBookmark(1),
            A::SetBookmark(2),
            A::SetBookmark(3),
            A::SetBookmark(4),
            A::SetBookmark(5),
            A::SetBookmark(6),
            A::SetBookmark(7),
            A::SetBookmark(8),
            A::SetBookmark(9),
        ],
        "Give the current folder bookmark digit 0..9",
    ),
    bound(
        &[A::Tree],
        "Folder tree (Left/Right fold, type to search, Enter goes)",
    ),
    bound(
        &[A::DriveLeft, A::DriveRight],
        "Drives / mount points for the left / right panel",
    ),
    Row::Fixed(
        "P (in find results)",
        "Show the results as a temporary panel",
    ),
    bound(&[A::GoParent], "Leave a temporary panel"),
    Row::Section("Files"),
    bound(&[A::Help], "This list"),
    bound(&[A::UserMenu], "User menu ([[menu]] in the config)"),
    bound(
        &[A::View],
        "View: text, hex, documents (PDF, Word, Excel, PowerPoint, OpenDocument) as text, images full screen; on folders: sizes (Esc stops)",
    ),
    bound(
        &[A::Edit],
        "Edit in the built-in editor (F2 save, F7 find, Ctrl+Z/R undo/redo, Ctrl+Y delete line)",
    ),
    bound(&[A::EditExternal], "Edit in $VISUAL, $EDITOR"),
    bound(&[A::Copy, A::CopyHere], "Copy / copy within the panel"),
    bound(&[A::Move, A::Rename], "Move / rename"),
    bound(&[A::Mkdir], "Make folder"),
    bound(&[A::Trash], "Move to trash"),
    bound(&[A::Delete], "Delete permanently"),
    bound(
        &[A::Undo],
        "Undo the last trash, move, rename or new folder",
    ),
    bound(&[A::Find], "Find files"),
    bound(&[A::MultiRename], "Multi-rename (also F9 → Commands)"),
    bound(&[A::EditorRename], "Rename in $EDITOR (also F9 → Commands)"),
    bound(&[A::Attributes], "Attributes"),
    bound(&[A::Link], "Create link"),
    bound(&[A::Compare], "Compare folders (selects differences)"),
    bound(&[A::Checkpoint], "Checkpoint: snapshot this folder"),
    bound(
        &[A::Changes],
        "Changes since the checkpoint (Enter diff, F5 restore)",
    ),
    bound(&[A::Diff], "Diff the file against git HEAD or a checkpoint"),
    bound(
        &[A::ArchiveAdd],
        "Add to a new archive (zip, tar.gz, tar.zst)",
    ),
    bound(&[A::Commands], "Commands menu"),
    bound(
        &[A::Options],
        "Options; Commands… for more tools; Edit config reloads it",
    ),
    bound(&[A::EditConfig], "Edit the config file"),
    bound(&[A::Quit], "Quit"),
    bound(&[A::Jobs], "Background jobs (Del cancels)"),
    Row::Section("Archives"),
    bound(
        &[A::Open, A::EnterDir],
        "Open an archive as a folder (Ctrl+PgDn: any file); .. leaves",
    ),
    bound(&[A::Copy], "In an archive: extract to the other panel"),
    bound(
        &[A::View],
        "In an archive: view the file (Esc cancels reading)",
    ),
    Row::Section("SFTP"),
    bound(
        &[A::Connect],
        "Connect to an SFTP host (or type sftp://user@host:port/path)",
    ),
    Row::Fixed(
        "F5  F7  F8  Shift+F6",
        "On a host: upload, download, make folder, delete, rename",
    ),
    Row::Section("Viewer"),
    Row::Fixed("Arrows PgUp PgDn Home End", "Scroll"),
    Row::Fixed("F2", "Wrap lines"),
    Row::Fixed("F4", "Hex"),
    Row::Fixed("F5", "Syntax highlighting on/off"),
    Row::Fixed("F7  Shift+F7  Alt+F7", "Search / next / previous"),
    Row::Fixed("F  Ctrl+F", "Follow the end of a growing file"),
    Row::Fixed("Esc  F3  F10", "Close"),
];

/// What the vim preset's bare keys do, for the help section.
fn vim_rows() -> Vec<(String, String)> {
    let mut rows = vec![(
        String::new(),
        "Vim keys (empty command line; type a space first to start a command with one)".into(),
    )];
    rows.push(("gg".into(), "First entry".into()));
    rows.push(("g<other>".into(), "Types both (git, grep …)".into()));
    for (c, action) in EMPTY_LINE_VIM {
        let what = match action {
            A::CursorDown => "Cursor down",
            A::CursorUp => "Cursor up",
            A::GoParent => "Parent directory",
            A::Open => "Enter directory / open file",
            A::CursorEnd => "Last entry",
            A::QuickSearch => "Quick search",
            _ => action.name(),
        };
        rows.push((c.to_string(), what.into()));
    }
    rows
}

/// `chord` for help, marked `*` when terminals without the kitty
/// keyboard protocol cannot send it.
fn shown(chord: &KeyChord) -> String {
    let mark = if terminal_limit(chord).is_some() {
        "*"
    } else {
        ""
    };
    format!("{}{mark}", pretty(chord))
}

/// The number in a digit or function key.
fn key_number(key: Key) -> Option<u32> {
    match key {
        Key::Char(c) => c.to_digit(10),
        Key::F(n) => Some(u32::from(n)),
        _ => None,
    }
}

/// Three or more chords that differ only in a run of consecutive digits
/// or function keys, written as a range: `Ctrl+F3..F7`, `Ctrl+1..4`.
fn range(chords: &[KeyChord]) -> Option<String> {
    let (first, last) = (chords.first()?, chords.last()?);
    if chords.len() < 3 {
        return None;
    }
    let base = key_number(first.key)?;
    for (i, c) in chords.iter().enumerate() {
        let same_kind = matches!(
            (c.key, first.key),
            (Key::Char(_), Key::Char(_)) | (Key::F(_), Key::F(_))
        );
        let same_mods = (c.ctrl, c.alt, c.shift) == (first.ctrl, first.alt, first.shift);
        if !same_kind || !same_mods || key_number(c.key) != Some(base + i as u32) {
            return None;
        }
    }
    let end = pretty(last);
    let end = end.rsplit('+').next().unwrap_or(&end);
    Some(format!("{}..{end}", shown(first)))
}

/// The keys of `actions` in `keymap`.
fn keys_of(keymap: &Keymap, actions: &[Action]) -> String {
    let per_action: Vec<Vec<KeyChord>> = actions.iter().map(|a| keymap.chords(*a)).collect();
    if per_action.iter().all(|c| c.len() == 1) {
        let singles: Vec<KeyChord> = per_action.iter().map(|c| c[0]).collect();
        if let Some(text) = range(&singles) {
            return text;
        }
    }
    per_action
        .iter()
        .filter(|chords| !chords.is_empty())
        .map(|chords| chords.iter().map(shown).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("  ")
}

/// The help lines for `keymap`: key and description; an empty key starts
/// a section named by the description.
pub fn help_lines(keymap: &Keymap) -> Vec<(String, String)> {
    let mut out = vec![(
        String::new(),
        "Keys marked * need a terminal with the kitty keyboard protocol".into(),
    )];
    for row in LAYOUT {
        match row {
            Row::Section(name) => out.push((String::new(), (*name).into())),
            Row::Fixed(keys, what) => out.push(((*keys).into(), (*what).into())),
            Row::Bound {
                extra,
                actions,
                what,
            } => {
                let keys = keys_of(keymap, actions);
                let label = match (extra.is_empty(), keys.is_empty()) {
                    (true, true) => continue,
                    (true, false) => keys,
                    (false, true) => (*extra).to_owned(),
                    (false, false) => format!("{extra}  {keys}"),
                };
                out.push((label, (*what).into()));
            }
        }
        if matches!(row, Row::Section("Selection")) && keymap.preset() == KeymapPreset::Vim {
            let at = out.len() - 1;
            for (i, line) in vim_rows().into_iter().enumerate() {
                out.insert(at + i, line);
            }
        }
    }
    out
}

impl App {
    /// The F1 key list for the keymap in effect.
    pub fn help_lines(&self) -> Vec<(String, String)> {
        help_lines(self.keymap())
    }
}
