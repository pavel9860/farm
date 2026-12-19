//! Parsers for the listings of `7z` and `bsdtar`.

use super::*;

/// Parses `7z l -slt` output into raw entries.
pub(crate) fn parse_7z(text: &str) -> Vec<RawEntry> {
    let mut out = Vec::new();
    let text = text.replace("\r\n", "\n");
    let Some((_, body)) = text.split_once("\n----------") else {
        return out;
    };
    for block in body.split("\n\n") {
        let mut path = None;
        let mut folder = false;
        let mut size = 0;
        let mut modified = None;
        let mut perms = None;
        let mut encrypted = false;
        let mut link = None;
        for line in block.lines() {
            let Some((key, value)) = line
                .split_once(" = ")
                .or_else(|| line.strip_suffix(" =").map(|k| (k, "")))
            else {
                continue;
            };
            match key.trim() {
                "Path" => path = Some(value.to_owned()),
                "Folder" => folder = value.trim() == "+",
                "Size" => size = value.trim().parse().unwrap_or(0),
                "Modified" => modified = parse_7z_time(value.trim()),
                "Attributes" => {
                    perms = value
                        .split_whitespace()
                        .find(|w| w.len() == 10 && w[1..].chars().all(|c| "rwxsStT-".contains(c)))
                        .map(str::to_owned);
                    if value.starts_with('D') {
                        folder = true;
                    }
                }
                "Encrypted" => encrypted = value.trim() == "+",
                "Symbolic Link" if !value.is_empty() => link = Some(value.to_owned()),
                _ => {}
            }
        }
        let Some(path) = path else { continue };
        let is_link = link.is_some() || perms.as_deref().is_some_and(|p| p.starts_with('l'));
        let kind = if folder {
            VfsKind::Dir
        } else if is_link {
            VfsKind::Symlink {
                target: link.unwrap_or_default(),
            }
        } else {
            VfsKind::File
        };
        let data = if kind == VfsKind::File {
            DataRef::Name(path.clone())
        } else {
            DataRef::None
        };
        // Windows builds of 7-Zip print backslash separators.
        let shown = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path
        };
        let mut raw = RawEntry::new(shown, kind, size, data);
        raw.modified = modified;
        raw.mode = perms.as_deref().map(mode_of);
        raw.encrypted = encrypted;
        out.push(raw);
    }
    out
}

/// `2024-01-02 03:04:05[.fraction]` as UTC.
pub(super) fn parse_7z_time(text: &str) -> Option<std::time::SystemTime> {
    let (date, time) = text.split_once(' ')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
    let time = time.split('.').next()?;
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, s) = (t.next()??, t.next()??, t.next()??);
    let days = crate::vfs::zip::days_from_civil(y, u32::try_from(m).ok()?, u32::try_from(dd).ok()?);
    let secs = u64::try_from(days * 86_400 + h * 3600 + mi * 60 + s).ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

/// Permission bits of an `ls`-style string like `-rwxr-x---`.
pub(super) fn mode_of(perms: &str) -> u32 {
    let bits: Vec<char> = perms.chars().skip(1).collect();
    let mut mode = 0;
    for (i, c) in bits.iter().take(9).enumerate() {
        if *c != '-' && !matches!(c, 'S' | 'T') {
            mode |= 1 << (8 - i);
        }
    }
    mode
}

/// Parses `bsdtar -tv` output (`ls -l` style lines) into raw entries.
pub(crate) fn parse_bsdtar(text: &str) -> Vec<RawEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        let mut fields = Vec::new();
        for _ in 0..8 {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            fields.push(&rest[..end]);
            rest = &rest[end..];
        }
        let name = rest.strip_prefix(' ').unwrap_or(rest);
        if fields.len() < 8 || name.is_empty() || fields[0].len() != 10 {
            continue;
        }
        let perms = fields[0];
        let size = fields[4].parse().unwrap_or(0);
        let (name, kind) = match perms.chars().next() {
            Some('d') => (name.to_owned(), VfsKind::Dir),
            Some('l') => match name.split_once(" -> ") {
                Some((n, t)) => (
                    n.to_owned(),
                    VfsKind::Symlink {
                        target: t.to_owned(),
                    },
                ),
                None => (name.to_owned(), VfsKind::Other),
            },
            Some('-') => match name.split_once(" link to ") {
                Some((n, _)) => (n.to_owned(), VfsKind::Other),
                None => (name.to_owned(), VfsKind::File),
            },
            _ => (name.to_owned(), VfsKind::Other),
        };
        let data = if kind == VfsKind::File {
            DataRef::Name(name.clone())
        } else {
            DataRef::None
        };
        let mut raw = RawEntry::new(name, kind, size, data);
        raw.mode = Some(mode_of(perms));
        out.push(raw);
    }
    out
}
