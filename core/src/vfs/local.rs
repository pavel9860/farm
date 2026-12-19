//! Reads of plain local paths.

use super::{VfsEntry, VfsKind};
use std::fs;
use std::io;
use std::path::Path;

pub(super) fn local_stat(path: &Path) -> io::Result<VfsEntry> {
    let meta = fs::symlink_metadata(path)?;
    let ft = meta.file_type();
    let kind = if ft.is_dir() {
        VfsKind::Dir
    } else if ft.is_file() {
        VfsKind::File
    } else if ft.is_symlink() {
        VfsKind::Symlink {
            target: fs::read_link(path)
                .map(|t| t.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    } else {
        VfsKind::Other
    };
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let mode = None;
    Ok(VfsEntry {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size: if kind == VfsKind::File { meta.len() } else { 0 },
        kind,
        modified: meta.modified().ok(),
        mode,
        encrypted: false,
        link_to_dir: false,
    })
}

pub(super) fn local_read_dir(dir: &Path) -> io::Result<Vec<VfsEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Ok(e) = local_stat(&entry.path()) {
            out.push(e);
        }
    }
    Ok(out)
}
