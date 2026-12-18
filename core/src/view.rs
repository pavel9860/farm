//! Panel view modes, their column sets, and cell formatting.

use crate::entry::EntryKind;

/// How a panel lays out its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewMode {
    /// Names only, several columns of them.
    Brief,
    /// Name, size and modification time.
    #[default]
    Full,
    /// One wide name column plus size.
    Wide,
    /// Full plus permissions.
    Detailed,
}

/// A column a view mode shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    /// The entry name.
    Name,
    /// Human-readable size (see [`format_size`]).
    Size,
    /// Modification time.
    Modified,
    /// Type and permission bits (see [`format_mode`]).
    Permissions,
    /// Git status code (see [`GitMark::code`](crate::git::GitMark::code));
    /// added after the name inside git work trees, never by a view mode.
    Git,
}

/// The columns shown by `mode`, left to right.
pub fn columns_for(mode: ViewMode) -> &'static [Column] {
    match mode {
        ViewMode::Brief => &[Column::Name],
        ViewMode::Wide => &[Column::Name, Column::Size],
        ViewMode::Full => &[Column::Name, Column::Size, Column::Modified],
        ViewMode::Detailed => &[
            Column::Name,
            Column::Size,
            Column::Modified,
            Column::Permissions,
        ],
    }
}

const UNITS: [char; 6] = ['K', 'M', 'G', 'T', 'P', 'E'];

/// Formats a byte count in binary units, at most five characters wide:
/// exact bytes below 1024 (`"1023"`), one decimal below 10 units
/// (`"1.2K"`, `"5.0G"`), whole units otherwise (`"34M"`, `"1023K"`).
/// Values round half up; a value that rounds to 1024 of a unit is shown
/// in the next unit (`"1.0M"`).
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return bytes.to_string();
    }
    let bytes = u128::from(bytes);
    let mut unit = 0;
    loop {
        let scale = 1u128 << (10 * (unit + 1));
        let tenths = (bytes * 10 + scale / 2) / scale;
        if tenths < 100 {
            return format!("{}.{}{}", tenths / 10, tenths % 10, UNITS[unit]);
        }
        let whole = (bytes + scale / 2) / scale;
        if whole < 1024 || unit + 1 == UNITS.len() {
            return format!("{whole}{}", UNITS[unit]);
        }
        unit += 1;
    }
}

/// Formats an entry's type and permissions as `ls -l` does
/// (`"drwxr-xr-x"`, with `s`/`S`/`t`/`T` for setuid, setgid and sticky).
/// The type letter is `d`, `l`, `-` or `?` (special or unknown). Unknown
/// permissions show as `?`.
pub fn format_mode(mode: Option<u32>, kind: &EntryKind) -> String {
    let mut out = String::with_capacity(10);
    out.push(match kind {
        EntryKind::Dir => 'd',
        EntryKind::Symlink { .. } => 'l',
        EntryKind::File => '-',
        EntryKind::Other => '?',
    });
    let Some(mode) = mode else {
        out.push_str("?????????");
        return out;
    };
    // (read bit, write bit, execute bit, special bit, special letter)
    let triples = [
        (0o400, 0o200, 0o100, 0o4000, 's'),
        (0o040, 0o020, 0o010, 0o2000, 's'),
        (0o004, 0o002, 0o001, 0o1000, 't'),
    ];
    for (r, w, x, special, letter) in triples {
        out.push(if mode & r != 0 { 'r' } else { '-' });
        out.push(if mode & w != 0 { 'w' } else { '-' });
        out.push(match (mode & x != 0, mode & special != 0) {
            (true, true) => letter,
            (false, true) => letter.to_ascii_uppercase(),
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    out
}
