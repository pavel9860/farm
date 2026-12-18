//! Name-keyed selection for one panel.
//!
//! Selection is keyed by exact file name within the panel's current
//! directory, so it survives re-sorting, filtering and refreshes without
//! index bookkeeping. Each name carries the byte size it contributes, so
//! the selected total is maintained in O(1).

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::{OsStr, OsString};

/// A set of selected file names with their sizes.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    items: HashMap<OsString, u64>,
    /// Wide enough that summing many huge (e.g. sparse) sizes cannot overflow.
    bytes: u128,
}

impl Selection {
    /// An empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `name` is selected.
    pub fn contains(&self, name: &OsStr) -> bool {
        self.items.contains_key(name)
    }

    /// Selects `name`, counting `size` bytes. Re-inserting updates the size.
    pub fn insert(&mut self, name: &OsStr, size: u64) {
        match self.items.entry(name.to_os_string()) {
            Entry::Occupied(mut slot) => {
                self.bytes = self.bytes - u128::from(*slot.get()) + u128::from(size);
                slot.insert(size);
            }
            Entry::Vacant(slot) => {
                self.bytes += u128::from(size);
                slot.insert(size);
            }
        }
    }

    /// Deselects `name`; returns whether it was selected.
    pub fn remove(&mut self, name: &OsStr) -> bool {
        match self.items.remove(name) {
            Some(size) => {
                self.bytes -= u128::from(size);
                true
            }
            None => false,
        }
    }

    /// Flips `name`; returns whether it is selected afterwards.
    pub fn toggle(&mut self, name: &OsStr, size: u64) -> bool {
        if self.remove(name) {
            false
        } else {
            self.insert(name, size);
            true
        }
    }

    /// Deselects everything.
    pub fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
    }

    /// Number of selected names.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Sum of the sizes recorded for the selected names, saturating at
    /// `u64::MAX`.
    pub fn bytes(&self) -> u64 {
        u64::try_from(self.bytes).unwrap_or(u64::MAX)
    }

    /// Keeps only names for which `current_size` returns `Some`, updating
    /// their sizes to the returned value.
    pub fn retain_present(&mut self, mut current_size: impl FnMut(&OsStr) -> Option<u64>) {
        let mut bytes = 0u128;
        self.items.retain(|name, size| match current_size(name) {
            Some(new_size) => {
                *size = new_size;
                bytes += u128::from(new_size);
                true
            }
            None => false,
        });
        self.bytes = bytes;
    }

    /// Iterates over the selected names in no particular order.
    pub fn names(&self) -> impl Iterator<Item = &OsStr> {
        self.items.keys().map(OsString::as_os_str)
    }
}
