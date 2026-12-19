//! Path and visibility helpers of the panel model.

use super::*;

/// Makes `path` canonical-looking without touching the filesystem: drops
/// `.` components and resolves `..` against the preceding component, the
/// way a shell's logical `cd` does. `..` at the root stays at the root;
/// leading `..` of a relative path are kept.
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::ParentDir | Component::CurDir) | None => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}

/// The first component of `descendant` below `ancestor`, if `descendant`
/// lies strictly inside it.
pub(super) fn child_toward(ancestor: &Path, descendant: &Path) -> Option<OsString> {
    match descendant
        .strip_prefix(ancestor)
        .ok()?
        .components()
        .next()?
    {
        Component::Normal(name) => Some(name.to_os_string()),
        _ => None,
    }
}

pub(super) fn is_visible(entry: &PanelEntry, show_hidden: bool, filter: Option<&Mask>) -> bool {
    if entry.is_parent {
        return true;
    }
    if entry.hidden && !show_hidden {
        return false;
    }
    entry.is_dir() || filter.is_none_or(|mask| mask.matches(&entry.file_name))
}

/// Bytes an entry contributes to the selection total; directories count
/// as zero because their metadata size says nothing about their contents.
pub(super) fn selectable_size(entry: &PanelEntry) -> u64 {
    if entry.is_dir() { 0 } else { entry.size }
}
