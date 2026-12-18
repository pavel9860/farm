//! Paths inside a VFS backend and the rules that make untrusted archive
//! entry names safe to show and extract.

use std::fmt;

/// A normalized path inside a backend: `/`-separated components with no
/// leading or trailing separator; the empty path is the root.
///
/// Every component is non-empty, is not `.` or `..`, and contains no `/`,
/// `\` or NUL, so joining a `VPath` below a local directory can never
/// leave that directory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VPath(String);

/// Why an archive entry name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// The name contains a NUL character.
    Nul,
    /// The name is absolute (`/x`, `\x`, `C:x`, `//server/x`).
    Absolute,
    /// A component is `..`.
    ParentDir,
    /// Nothing is left after dropping empty and `.` components.
    Empty,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NameError::Nul => "the name contains a NUL character",
            NameError::Absolute => "the name is an absolute path",
            NameError::ParentDir => "the name contains a `..` component",
            NameError::Empty => "the name is empty",
        })
    }
}

/// Whether `name` starts with a Windows drive specification (`C:`).
fn has_drive(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

impl VPath {
    /// The root path.
    pub fn root() -> VPath {
        VPath(String::new())
    }

    /// Normalizes an untrusted entry name. Both `/` and `\` separate
    /// components; empty and `.` components are dropped. Absolute names,
    /// names with a `..` component or a NUL, and names that normalize to
    /// nothing are refused.
    pub fn from_entry_name(raw: &str) -> Result<VPath, NameError> {
        if raw.contains('\0') {
            return Err(NameError::Nul);
        }
        if raw.starts_with(['/', '\\']) || has_drive(raw) {
            return Err(NameError::Absolute);
        }
        let mut out = String::with_capacity(raw.len());
        for part in raw.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => return Err(NameError::ParentDir),
                part => {
                    if !out.is_empty() {
                        out.push('/');
                    }
                    out.push_str(part);
                }
            }
        }
        if out.is_empty() {
            return Err(NameError::Empty);
        }
        Ok(VPath(out))
    }

    /// Parses a path as typed or stored by farm itself: like
    /// [`from_entry_name`](Self::from_entry_name), except that a leading
    /// separator is allowed and the root (`""` or `/`) is accepted.
    pub fn parse(text: &str) -> Option<VPath> {
        let trimmed = text.trim_start_matches(['/', '\\']);
        if trimmed.is_empty() {
            return Some(VPath::root());
        }
        VPath::from_entry_name(trimmed).ok()
    }

    /// The path as a `/`-separated string without a leading `/`.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is the root.
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The child `name`, which must be a single valid component.
    pub fn join(&self, name: &str) -> Option<VPath> {
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\\', '\0'])
            || (self.is_root() && has_drive(name))
        {
            return None;
        }
        Some(if self.is_root() {
            VPath(name.to_owned())
        } else {
            VPath(format!("{}/{name}", self.0))
        })
    }

    /// The parent path; `None` for the root.
    pub fn parent(&self) -> Option<VPath> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.rfind('/') {
            Some(at) => VPath(self.0[..at].to_owned()),
            None => VPath::root(),
        })
    }

    /// The last component; `None` for the root.
    pub fn file_name(&self) -> Option<&str> {
        if self.is_root() {
            return None;
        }
        Some(self.0.rsplit('/').next().unwrap_or(&self.0))
    }

    /// The components, outermost first.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|c| !c.is_empty())
    }

    /// Whether `self` is `other` or lies below it.
    pub fn starts_with(&self, other: &VPath) -> bool {
        other.is_root()
            || self.0 == other.0
            || (self.0.starts_with(&other.0) && self.0.as_bytes().get(other.0.len()) == Some(&b'/'))
    }

    /// `self` relative to `base`, if it lies at or below it.
    pub fn strip_prefix(&self, base: &VPath) -> Option<VPath> {
        if !self.starts_with(base) {
            return None;
        }
        if base.is_root() {
            return Some(self.clone());
        }
        Some(VPath(
            self.0[base.0.len()..].trim_start_matches('/').to_owned(),
        ))
    }
}

impl fmt::Display for VPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", self.0)
    }
}

/// Resolves a symbolic link's `target`, stored in the entry at `link`,
/// lexically against the link's folder. Returns the path it points to
/// inside the same tree, or `None` when the target is absolute or climbs
/// above the root.
pub fn resolve_link(link: &VPath, target: &str) -> Option<VPath> {
    if target.is_empty() || target.contains('\0') || target.starts_with(['/', '\\']) {
        return None;
    }
    if has_drive(target) {
        return None;
    }
    let parent = link.parent().unwrap_or_default();
    let mut stack: Vec<&str> = parent.components().collect();
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            part => stack.push(part),
        }
    }
    let joined = stack.join("/");
    Some(VPath(joined))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_names_are_normalized() {
        let ok = |s: &str| VPath::from_entry_name(s).map(|p| p.0);
        assert_eq!(ok("a/b"), Ok("a/b".into()));
        assert_eq!(ok("./a//b/"), Ok("a/b".into()));
        assert_eq!(ok("a\\b"), Ok("a/b".into()));
        assert_eq!(ok("/etc/passwd"), Err(NameError::Absolute));
        assert_eq!(ok("\\x"), Err(NameError::Absolute));
        assert_eq!(ok("C:x"), Err(NameError::Absolute));
        assert_eq!(ok("a/../b"), Err(NameError::ParentDir));
        assert_eq!(ok("a\\..\\..\\b"), Err(NameError::ParentDir));
        assert_eq!(ok("a\0b"), Err(NameError::Nul));
        assert_eq!(ok("./"), Err(NameError::Empty));
        assert_eq!(ok("..."), Ok("...".into()));
    }

    #[test]
    fn joins_and_parents() {
        let p = VPath::parse("/a/b").unwrap();
        assert_eq!(p.as_str(), "a/b");
        assert_eq!(p.parent().unwrap().as_str(), "a");
        assert_eq!(p.parent().unwrap().parent(), Some(VPath::root()));
        assert_eq!(VPath::root().parent(), None);
        assert_eq!(p.file_name(), Some("b"));
        assert_eq!(p.join("c").unwrap().as_str(), "a/b/c");
        assert!(p.join("..").is_none());
        assert!(p.join("x/y").is_none());
        assert!(p.starts_with(&VPath::parse("a").unwrap()));
        assert!(
            !VPath::parse("ab")
                .unwrap()
                .starts_with(&VPath::parse("a").unwrap())
        );
        assert_eq!(
            p.strip_prefix(&VPath::parse("a").unwrap())
                .unwrap()
                .as_str(),
            "b"
        );
        assert_eq!(p.to_string(), "/a/b");
    }

    #[test]
    fn link_targets_resolve_inside_the_tree() {
        let link = VPath::parse("a/b/l").unwrap();
        assert_eq!(resolve_link(&link, "../c").unwrap().as_str(), "a/c");
        assert_eq!(resolve_link(&link, "../../c").unwrap().as_str(), "c");
        assert_eq!(resolve_link(&link, "../../../c"), None);
        assert_eq!(resolve_link(&link, "/etc"), None);
        assert_eq!(resolve_link(&link, "x").unwrap().as_str(), "a/b/x");
    }
}
