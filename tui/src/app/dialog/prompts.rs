//! Confirmation, conflict, error, menu and message dialogs.

use super::*;

/// What a confirmation dialog confirms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmKind {
    /// F8.
    Trash(Vec<PathBuf>),
    /// Shift+F8 / Shift+Del.
    Delete(Vec<PathBuf>),
    /// F10.
    Quit,
    /// Esc in the editor with unsaved changes.
    EditorDiscard,
    /// A user-menu command marked `confirm`.
    RunCommand {
        /// The expanded command line.
        cmd: String,
        /// Where to run it.
        cwd: PathBuf,
    },
    /// An SFTP host's key is unknown: trust it?
    TrustHost,
    /// F8 on an SFTP host (always permanent).
    RemoteDelete(Vec<farm_core::vfs::Location>),
}

/// A yes/no question; button 0 confirms, the last button cancels.
#[derive(Debug, Clone)]
pub struct Confirm {
    /// What confirming does.
    pub kind: ConfirmKind,
    /// Frame title.
    pub title: String,
    /// Body lines.
    pub lines: Vec<String>,
    /// Button captions.
    pub buttons: Vec<String>,
    /// Focused button.
    pub focus: usize,
    /// Destructive: drawn as a warning.
    pub danger: bool,
}

/// A destination file exists; how should the job proceed?
#[derive(Debug, Clone)]
pub struct ConflictPrompt {
    /// The asking job.
    pub id: JobId,
    /// Source file.
    pub src: PathBuf,
    /// Existing destination.
    pub dest: PathBuf,
    /// Source size.
    pub src_size: u64,
    /// Source modification time.
    pub src_modified: Option<SystemTime>,
    /// Destination size.
    pub dest_size: u64,
    /// Destination modification time.
    pub dest_modified: Option<SystemTime>,
    /// "Apply to all" checkbox.
    pub apply_all: bool,
    /// Focused button.
    pub focus: usize,
}

/// Buttons of [`ConflictPrompt`], with their hotkeys.
pub const CONFLICT_BUTTONS: [(&str, char, ConflictAnswer); 5] = [
    ("Overwrite", 'o', ConflictAnswer::Overwrite),
    ("Skip", 's', ConflictAnswer::Skip),
    ("Newer", 'n', ConflictAnswer::OverwriteIfNewer),
    ("Rename", 'r', ConflictAnswer::RenameNew),
    ("Cancel job", 'c', ConflictAnswer::Cancel),
];

/// A job step failed; retry, skip or abort?
#[derive(Debug, Clone)]
pub struct ErrorPrompt {
    /// The failing job.
    pub id: JobId,
    /// What failed.
    pub path: PathBuf,
    /// Why.
    pub message: String,
    /// Focused button.
    pub focus: usize,
}

/// Buttons of [`ErrorPrompt`], with their hotkeys.
pub const ERROR_BUTTONS: [(&str, char, ErrorAnswer); 4] = [
    ("Retry", 'r', ErrorAnswer::Retry),
    ("Skip", 's', ErrorAnswer::Skip),
    ("Skip all", 'a', ErrorAnswer::SkipAll),
    ("Abort", 'b', ErrorAnswer::Abort),
];

/// What a menu lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuKind {
    /// Alt+F12: directories, most recent first.
    FolderHistory(Vec<PathBuf>),
    /// Alt+F8: commands, most recent first.
    CommandHistory(Vec<String>),
    /// F9: options of the active panel and the app.
    Options,
    /// F2: the user menu from the config.
    User(Vec<MenuEntry>),
    /// F9 → Commands: the tools.
    Tools,
}

/// A vertical list to pick from.
#[derive(Debug, Clone)]
pub struct Menu {
    /// What the items are.
    pub kind: MenuKind,
    /// Frame title.
    pub title: String,
    /// Item captions with an optional right-aligned hint.
    pub items: Vec<(String, String)>,
    /// Highlighted item.
    pub cursor: usize,
}

/// Information to acknowledge.
#[derive(Debug, Clone)]
pub struct Message {
    /// Frame title.
    pub title: String,
    /// Body lines.
    pub lines: Vec<String>,
    /// Drawn as an error.
    pub error: bool,
}
