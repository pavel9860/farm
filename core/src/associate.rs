//! File-type associations: what opening a file should do.

use crate::glob::{Mask, MaskError};
use std::ffi::OsStr;

/// How to open a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Association {
    /// Run this command line (the caller substitutes the file).
    ExternalCommand(String),
    /// Open in the built-in viewer.
    InternalViewer,
    /// Hand the file to the operating system's default application.
    SystemDefault,
}

static SYSTEM_DEFAULT: Association = Association::SystemDefault;

/// Masks recognised as text by the built-in defaults.
const TEXT_MASK: &str = "*.txt,*.md,*.rs,*.toml,*.log";

/// Ordered association rules; the last matching rule wins.
#[derive(Debug, Clone)]
pub struct AssociationTable {
    rules: Vec<(Mask, Association)>,
}

impl AssociationTable {
    /// A table with the built-in defaults: common text files open in the
    /// internal viewer.
    pub fn new() -> Self {
        let mut table = Self::empty();
        if let Ok(mask) = Mask::new(TEXT_MASK) {
            table.add_rule(mask, Association::InternalViewer);
        }
        table
    }

    /// A table with no rules: everything resolves to
    /// [`Association::SystemDefault`].
    pub fn empty() -> Self {
        AssociationTable { rules: Vec::new() }
    }

    /// Appends a rule; it takes priority over every earlier rule.
    pub fn add_rule(&mut self, mask: Mask, association: Association) {
        self.rules.push((mask, association));
    }

    /// Parses `mask` and appends a rule for it.
    pub fn add_rule_str(&mut self, mask: &str, association: Association) -> Result<(), MaskError> {
        self.add_rule(Mask::new(mask)?, association);
        Ok(())
    }

    /// The association for a file name: the last rule whose mask matches,
    /// or [`Association::SystemDefault`] when none does.
    pub fn resolve(&self, file_name: &OsStr) -> &Association {
        self.rules
            .iter()
            .rev()
            .find(|(mask, _)| mask.matches(file_name))
            .map_or(&SYSTEM_DEFAULT, |(_, association)| association)
    }
}

impl Default for AssociationTable {
    fn default() -> Self {
        Self::new()
    }
}
