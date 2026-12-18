//! Panel sort ordering.
//!
//! The parent row always comes first. With `dirs_first`, entries that can
//! be entered (directories and symlinks to directories) come next, in
//! the same order as files; `reverse` never moves directories below files.
//! `reverse` flips only the primary key: ties are always broken by
//! ascending natural name, then exact name, then read order, so the order
//! is total and deterministic. Sort keys are computed once per entry
//! (and can be reused across re-sorts via [`SortKeys`]), never per
//! comparison.

use crate::entry::PanelEntry;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::time::SystemTime;

/// The primary attribute to sort by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortKey {
    /// Case-insensitive natural name order ("file2" before "file10").
    Name,
    /// Extension (natural, case-insensitive), then name. No extension
    /// sorts before any extension.
    Extension,
    /// Size, smallest first.
    Size,
    /// Modification time, oldest first; unknown times first.
    Modified,
    /// The order the directory was read in.
    Unsorted,
}

/// A complete sort specification for a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SortMode {
    /// Primary key.
    pub key: SortKey,
    /// Reverse the primary key's order.
    pub reverse: bool,
    /// Group enterable entries before files.
    pub dirs_first: bool,
}

impl Default for SortMode {
    fn default() -> Self {
        SortMode {
            key: SortKey::Name,
            reverse: false,
            dirs_first: true,
        }
    }
}

impl SortMode {
    /// The default mode with a different key.
    pub fn by(key: SortKey) -> Self {
        SortMode {
            key,
            ..SortMode::default()
        }
    }
}

/// Compares two strings in natural order: runs of ASCII digits compare by
/// numeric value (leading zeros ignored, any length), everything else by
/// code point. Callers wanting case-insensitivity pass folded strings.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    // Byte-wise comparison matches code point order for UTF-8, and digit
    // bytes never occur inside multi-byte sequences.
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (start_a, start_b) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let num_a = trim_zeros(&a[start_a..i]);
            let num_b = trim_zeros(&b[start_b..j]);
            let ord = num_a.len().cmp(&num_b.len()).then_with(|| num_a.cmp(num_b));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let first = digits
        .iter()
        .position(|&d| d != b'0')
        .unwrap_or(digits.len());
    &digits[first..]
}

/// Encodes a (folded) name so that plain byte comparison of encodings
/// equals [`natural_cmp`] of the names: each digit run becomes a `'0'`
/// marker, its significant-digit count as four big-endian bytes, then
/// the significant digits. Non-digit bytes are copied. Also returns the
/// offset in the encoding where the extension starting at byte `ext_start`
/// of `folded` begins (digit runs never cross the dot, so the encoded
/// extension is a suffix of the encoded name).
fn natural_key(folded: &str, ext_start: usize) -> (Box<[u8]>, usize) {
    let bytes = folded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() + 8);
    let mut ext_offset = None;
    let mut i = 0;
    while i < bytes.len() {
        if i == ext_start {
            ext_offset = Some(out.len());
        }
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let digits = trim_zeros(&bytes[start..i]);
            let len = u32::try_from(digits.len()).unwrap_or(u32::MAX);
            out.push(b'0');
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(digits);
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let ext_offset = ext_offset.unwrap_or(out.len());
    (out.into_boxed_slice(), ext_offset)
}

/// Sort keys for one entry.
#[derive(Debug, Clone)]
struct EntryKey {
    /// [`natural_key`] of the lowercased display name.
    name: Box<[u8]>,
    /// Where the extension starts within `name` (`name.len()` when none).
    ext: usize,
}

/// Order-preserving keys for a listing, computed once and reusable across
/// any number of re-sorts of that listing.
#[derive(Debug, Clone, Default)]
pub struct SortKeys {
    keys: Vec<EntryKey>,
}

impl SortKeys {
    /// Computes keys for every entry of `entries`.
    pub fn new(entries: &[PanelEntry]) -> Self {
        let keys = entries
            .iter()
            .map(|entry| {
                let folded = entry.name.to_lowercase();
                // Temporary panels name rows by relative path: only the
                // final component has an extension.
                let base = folded
                    .rfind(['/', std::path::MAIN_SEPARATOR])
                    .map_or(0, |i| i + 1);
                let ext_start = match folded.rfind('.') {
                    Some(dot) if dot > base && dot + 1 < folded.len() && !entry.is_parent => {
                        dot + 1
                    }
                    _ => folded.len(),
                };
                let (name, ext) = natural_key(&folded, ext_start);
                EntryKey { name, ext }
            })
            .collect();
        SortKeys { keys }
    }

    /// Number of entries the keys were computed for.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether there are no keys.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

fn group(entry: &PanelEntry, dirs_first: bool) -> u8 {
    if entry.is_parent {
        0
    } else if dirs_first && entry.is_dir() {
        1
    } else {
        2
    }
}

/// Big-endian value of the first 16 bytes (zero-padded). Comparing
/// prefixes never contradicts comparing the full slices; equal prefixes
/// fall back to the full comparison.
fn prefix(bytes: &[u8]) -> u128 {
    let mut buf = [0u8; 16];
    let n = bytes.len().min(16);
    buf[..n].copy_from_slice(&bytes[..n]);
    u128::from_be_bytes(buf)
}

/// Order-preserving integer for a modification time; unknown sorts first.
fn time_key(time: Option<SystemTime>) -> u128 {
    // Any Duration's nanosecond count is below 2^95, so the offset keeps
    // pre-epoch times positive and post-epoch times in range.
    const EPOCH: u128 = 1 << 100;
    match time.map(|t| t.duration_since(SystemTime::UNIX_EPOCH)) {
        None => 0,
        Some(Ok(after)) => EPOCH + after.as_nanos(),
        Some(Err(before)) => EPOCH - before.duration().as_nanos(),
    }
}

/// One row prepared for sorting. Most comparisons are settled by `group`
/// and `primary` alone, which keeps sorting cheap even unoptimized.
struct Item<'a> {
    group: u8,
    primary: u128,
    /// Full byte key behind `primary` when it is only a prefix.
    tail: &'a [u8],
    name: &'a [u8],
    exact: &'a OsStr,
    index: usize,
}

fn compare_items(a: &Item<'_>, b: &Item<'_>, reverse: bool) -> Ordering {
    if a.group != b.group {
        return if a.group < b.group {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let primary = if a.primary < b.primary {
        Ordering::Less
    } else if a.primary > b.primary {
        Ordering::Greater
    } else {
        a.tail.cmp(b.tail)
    };
    let primary = if reverse { primary.reverse() } else { primary };
    if primary != Ordering::Equal {
        return primary;
    }
    a.name
        .cmp(b.name)
        .then_with(|| a.exact.cmp(b.exact))
        .then_with(|| a.index.cmp(&b.index))
}

/// Reorders `indices` (positions into `entries`) according to `mode`,
/// using keys previously computed for exactly this `entries` slice.
///
/// # Panics
/// If an index is out of range or `keys` was built for a different
/// listing length.
pub fn sort_indices_with_keys(
    entries: &[PanelEntry],
    keys: &SortKeys,
    indices: &mut [usize],
    mode: SortMode,
) {
    assert_eq!(
        entries.len(),
        keys.len(),
        "sort keys do not match the listing"
    );
    let mut items: Vec<Item<'_>> = indices
        .iter()
        .map(|&index| {
            let entry = &entries[index];
            let key = &keys.keys[index];
            let (primary, tail): (u128, &[u8]) = match mode.key {
                SortKey::Name => (prefix(&key.name), &key.name),
                SortKey::Extension => (prefix(&key.name[key.ext..]), &key.name[key.ext..]),
                SortKey::Size => (u128::from(entry.size), &[]),
                SortKey::Modified => (time_key(entry.modified), &[]),
                SortKey::Unsorted => (index as u128, &[]),
            };
            Item {
                group: group(entry, mode.dirs_first),
                primary,
                tail,
                name: &key.name,
                exact: &entry.file_name,
                index,
            }
        })
        .collect();
    items.sort_unstable_by(|a, b| compare_items(a, b, mode.reverse));
    for (slot, item) in indices.iter_mut().zip(&items) {
        *slot = item.index;
    }
}

/// Reorders `indices` (positions into `entries`) according to `mode`.
/// Computes fresh keys; use [`sort_indices_with_keys`] to re-sort the
/// same listing repeatedly.
///
/// # Panics
/// If an index is out of range.
pub fn sort_indices(entries: &[PanelEntry], indices: &mut [usize], mode: SortMode) {
    sort_indices_with_keys(entries, &SortKeys::new(entries), indices, mode);
}

/// Sorts a listing in place according to `mode`.
pub fn sort_entries(entries: &mut Vec<PanelEntry>, mode: SortMode) {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    sort_indices(entries, &mut order, mode);
    let mut slots: Vec<Option<PanelEntry>> =
        std::mem::take(entries).into_iter().map(Some).collect();
    entries.extend(order.into_iter().filter_map(|i| slots[i].take()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn encoded_keys_order_like_natural_cmp(a in "[a0-9.x]{0,12}", b in "[a0-9.x]{0,12}") {
            let (ka, _) = natural_key(&a, a.len());
            let (kb, _) = natural_key(&b, b.len());
            prop_assert_eq!(ka.cmp(&kb), natural_cmp(&a, &b));
        }

        #[test]
        fn encoded_extension_is_the_key_of_the_extension(stem in "[a-z0-9]{1,6}", ext in "[a-z0-9]{1,6}") {
            let name = format!("{stem}.{ext}");
            let (key, offset) = natural_key(&name, stem.len() + 1);
            let (ext_key, _) = natural_key(&ext, ext.len());
            prop_assert_eq!(&key[offset..], &*ext_key);
        }
    }
}
