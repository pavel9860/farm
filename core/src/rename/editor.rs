//! Bulk rename through a text editor: names are written one per line,
//! the user edits them, and the edited lines are read back.

use crate::os_bytes;
use std::ffi::{OsStr, OsString};
use std::fmt;

/// Why names could not be written out or read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// A name contains a line break, so it cannot be edited as a line.
    LineBreakInName(OsString),
    /// A name is blank (only whitespace), and blank lines are ignored
    /// when the edited names are read back, which would shift every
    /// following name onto the wrong entry.
    BlankName(OsString),
    /// A name (or an edited line) cannot be represented as text on this
    /// platform.
    NotText,
    /// The edited file does not have one non-blank line per name.
    LineCount {
        /// Number of names written.
        expected: usize,
        /// Non-blank lines found.
        found: usize,
    },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::LineBreakInName(name) => write!(
                f,
                "\"{}\" contains a line break and cannot be edited as text",
                name.to_string_lossy()
            ),
            EditError::BlankName(name) => write!(
                f,
                "{:?} is blank and cannot be edited as a line",
                name.to_string_lossy()
            ),
            EditError::NotText => write!(f, "a name is not representable as text"),
            EditError::LineCount { expected, found } => write!(
                f,
                "expected {expected} non-blank line(s), found {found}; nothing renamed"
            ),
        }
    }
}

impl std::error::Error for EditError {}

/// The text to edit: each name on its own line, newline-terminated. Names
/// keep their exact bytes on Unix.
pub fn names_to_text<'a>(names: impl IntoIterator<Item = &'a OsStr>) -> Result<Vec<u8>, EditError> {
    let mut out = Vec::new();
    for name in names {
        let bytes = os_bytes::bytes(name).ok_or(EditError::NotText)?;
        if bytes.iter().any(|&b| b == b'\n' || b == b'\r') {
            return Err(EditError::LineBreakInName(name.to_os_string()));
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Err(EditError::BlankName(name.to_os_string()));
        }
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    Ok(out)
}

/// Reads edited names back: one per non-blank line, in order. Blank and
/// whitespace-only lines are ignored, `\r\n` line ends and a leading
/// UTF-8 byte-order mark are accepted, and anything else on a line is
/// kept as typed. Fails unless exactly `expected` names are found.
pub fn parse_edited(text: &[u8], expected: usize) -> Result<Vec<OsString>, EditError> {
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    let mut names = Vec::with_capacity(expected);
    for line in text.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        names.push(os_bytes::name(line).ok_or(EditError::NotText)?);
    }
    if names.len() != expected {
        return Err(EditError::LineCount {
            expected,
            found: names.len(),
        });
    }
    Ok(names)
}
