//! Folder bookmarks (Far's folder shortcuts / hotlist).
//!
//! A bookmark is a directory with an optional label and an optional digit
//! key `0`–`9`; a key belongs to at most one bookmark. The list keeps
//! insertion order and is stored as TOML (`bookmarks.toml`):
//!
//! ```toml
//! [[bookmark]]
//! key = 1
//! label = "sources"
//! path = "/home/me/src"
//! ```
//!
//! A path that is not valid Unicode is stored as `path_bytes`, an array
//! of its raw bytes (Unix only).

use crate::state::{path_bytes, path_from_bytes};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// File name of the bookmarks file inside the data directory.
pub const FILE_NAME: &str = "bookmarks.toml";

/// One bookmarked directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    /// The directory.
    pub path: PathBuf,
    /// User label; empty when none was given.
    pub label: String,
    /// Digit shortcut `0..=9`, if assigned.
    pub key: Option<u8>,
}

/// The bookmark list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

impl Bookmarks {
    /// An empty list.
    pub fn new() -> Bookmarks {
        Bookmarks::default()
    }

    /// Bookmarks in insertion order.
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    /// The bookmark with digit `key`.
    pub fn by_key(&self, key: u8) -> Option<&Bookmark> {
        self.items.iter().find(|b| b.key == Some(key))
    }

    /// Index of the bookmark for `path`.
    pub fn position(&self, path: &Path) -> Option<usize> {
        self.items.iter().position(|b| b.path == path)
    }

    /// Bookmarks `path` under the lowest free digit (none if all ten are
    /// taken). An existing bookmark for `path` is kept as it is. Returns
    /// the bookmark's index.
    pub fn add(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.position(&path) {
            return i;
        }
        let key = (0..=9).find(|k| self.by_key(*k).is_none());
        self.items.push(Bookmark {
            path,
            label: String::new(),
            key,
        });
        self.items.len() - 1
    }

    /// Gives digit `key` to `path` (Ctrl+Shift+digit), taking it from the
    /// bookmark that had it and adding `path` if it is not bookmarked
    /// yet. Keys above 9 are ignored. Returns the bookmark's index.
    pub fn set_key(&mut self, key: u8, path: PathBuf) -> Option<usize> {
        if key > 9 {
            return None;
        }
        for b in &mut self.items {
            if b.key == Some(key) {
                b.key = None;
            }
        }
        let i = match self.position(&path) {
            Some(i) => i,
            None => {
                self.items.push(Bookmark {
                    path,
                    label: String::new(),
                    key: None,
                });
                self.items.len() - 1
            }
        };
        self.items[i].key = Some(key);
        Some(i)
    }

    /// Removes bookmark `index`.
    pub fn remove(&mut self, index: usize) -> Option<Bookmark> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    /// Sets the label of bookmark `index` (trimmed).
    pub fn set_label(&mut self, index: usize, label: &str) {
        if let Some(b) = self.items.get_mut(index) {
            b.label = label.trim().to_owned();
        }
    }

    /// Serializes the list as TOML.
    pub fn to_toml(&self) -> String {
        let entries: Vec<Value> = self
            .items
            .iter()
            .filter_map(|b| {
                let mut t = Table::new();
                if let Some(key) = b.key {
                    t.insert("key".into(), Value::Integer(i64::from(key)));
                }
                if !b.label.is_empty() {
                    t.insert("label".into(), Value::String(b.label.clone()));
                }
                match b.path.to_str() {
                    Some(s) => {
                        t.insert("path".into(), Value::String(s.to_owned()));
                    }
                    None => {
                        let bytes = path_bytes(&b.path)?;
                        let array = bytes.into_iter().map(|x| Value::Integer(x.into()));
                        t.insert("path_bytes".into(), Value::Array(array.collect()));
                    }
                }
                Some(Value::Table(t))
            })
            .collect();
        let mut root = Table::new();
        root.insert("bookmark".into(), Value::Array(entries));
        format!("# farm folder bookmarks\n{root}")
    }

    /// Parses [`to_toml`](Self::to_toml)'s format. Returns the list and
    /// the number of entries skipped as invalid (no usable path, or a
    /// duplicate path); a key that is out of range or already taken is
    /// dropped from its entry. A file that is not TOML at all is an error.
    pub fn from_toml(text: &str) -> Result<(Bookmarks, usize), String> {
        let root: Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
        let mut list = Bookmarks::new();
        let mut skipped = 0;
        let entries = match root.get("bookmark") {
            None => return Ok((list, 0)),
            Some(Value::Array(entries)) => entries,
            Some(_) => return Err("`bookmark` must be an array of tables".into()),
        };
        for entry in entries {
            let Some(bookmark) = entry.as_table().and_then(parse_entry) else {
                skipped += 1;
                continue;
            };
            if list.position(&bookmark.path).is_some() {
                skipped += 1;
                continue;
            }
            let key = bookmark.key.filter(|k| list.by_key(*k).is_none());
            list.items.push(Bookmark { key, ..bookmark });
        }
        Ok((list, skipped))
    }
}

fn parse_entry(t: &Table) -> Option<Bookmark> {
    let path = match (t.get("path"), t.get("path_bytes")) {
        (Some(Value::String(s)), _) if !s.is_empty() => PathBuf::from(s),
        (None, Some(Value::Array(bytes))) => {
            let bytes: Option<Vec<u8>> = bytes
                .iter()
                .map(|v| v.as_integer().and_then(|i| u8::try_from(i).ok()))
                .collect();
            path_from_bytes(bytes?)?
        }
        _ => return None,
    };
    if !path.is_absolute() {
        return None;
    }
    let key = t
        .get("key")
        .and_then(Value::as_integer)
        .and_then(|k| u8::try_from(k).ok())
        .filter(|k| *k <= 9);
    let label = t
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Some(Bookmark { path, label, key })
}
