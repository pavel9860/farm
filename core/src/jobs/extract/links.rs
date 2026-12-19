//! Symlink creation for extraction.

use super::*;

pub(super) fn make_link_at(target: &str, at: &Path) -> io::Result<()> {
    let dir = at.parent().unwrap_or(Path::new("."));
    let mut tmp = TempFile::in_dir(dir);
    make_symlink(Path::new(target), at, &tmp.path)?;
    tmp.armed = true;
    let path = tmp.path.clone();
    rename_no_clobber(&path, at, false)?;
    tmp.armed = false;
    Ok(())
}

/// Whether a link target goes up (`..`) after going down into a named
/// entry. Such a target is resolved through whatever that entry is when
/// the link is followed, and that can be another extracted link (`y -> .`
/// makes `y/y/../..` the parent of the destination), so the lexical check
/// alone cannot vouch for it. Leading `..` components are resolved against
/// the link's own folder, which is a real folder inside the destination.
pub(super) fn climbs_after_descending(target: &str) -> bool {
    let mut descended = false;
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if descended => return true,
            ".." => {}
            _ => descended = true,
        }
    }
    false
}
