//! Git status of a folder's entries, from `git status --porcelain=v2 -z`.
//!
//! [`parse`] reads the porcelain output; [`DirStatus::from_report`] turns
//! the repository-wide records into one mark per entry of a folder, with
//! folders summing up their contents; [`run`] runs git with a timeout
//! and a cancel flag. Shelling out keeps the binary small and uses git's
//! own index caches (untracked cache, fsmonitor is disabled for safety).

mod run;

pub use run::{MAX_OUTPUT, diff, run};

use crate::os_bytes;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

/// The git state of one entry. Files carry git's two-letter code;
/// folders the union of their contents' states.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GitMark {
    /// Changes are staged in the index.
    pub staged: bool,
    /// The work tree differs from the index.
    pub modified: bool,
    /// Not tracked.
    pub untracked: bool,
    /// Ignored (only when the entry itself is ignored, never summed up).
    pub ignored: bool,
    /// Unmerged (a merge conflict).
    pub conflicted: bool,
    /// git's index and work-tree letters for a file (`.` for none).
    pub xy: Option<[u8; 2]>,
}

/// The most important state of a [`GitMark`], for colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitKind {
    /// Merge conflict.
    Conflicted,
    /// Unstaged changes.
    Modified,
    /// Staged changes only.
    Staged,
    /// Untracked.
    Untracked,
    /// Ignored.
    Ignored,
}

impl GitMark {
    fn untracked() -> GitMark {
        GitMark {
            untracked: true,
            xy: Some(*b"??"),
            ..GitMark::default()
        }
    }

    fn ignored() -> GitMark {
        GitMark {
            ignored: true,
            xy: Some(*b"!!"),
            ..GitMark::default()
        }
    }

    fn changed(xy: [u8; 2], conflicted: bool) -> GitMark {
        GitMark {
            staged: !conflicted && xy[0] != b'.',
            modified: !conflicted && xy[1] != b'.',
            conflicted,
            xy: Some(xy),
            ..GitMark::default()
        }
    }

    /// Adds a folder content's state to this folder's.
    fn absorb(&mut self, child: &GitMark) {
        self.staged |= child.staged;
        self.modified |= child.modified;
        self.untracked |= child.untracked;
        self.conflicted |= child.conflicted;
        self.xy = None;
    }

    /// The most important state, if any.
    pub fn kind(&self) -> Option<GitKind> {
        if self.conflicted {
            Some(GitKind::Conflicted)
        } else if self.modified {
            Some(GitKind::Modified)
        } else if self.staged {
            Some(GitKind::Staged)
        } else if self.untracked {
            Some(GitKind::Untracked)
        } else if self.ignored {
            Some(GitKind::Ignored)
        } else {
            None
        }
    }

    /// Two-character code: git's own letters for files (`M `, ` M`,
    /// `A `, `??`, `!!`, `UU`, …); for folders `M` in the first place if
    /// something inside is staged and `M` (or `?` for only untracked
    /// files) in the second if the work tree has changes, `UU` for a
    /// conflict inside.
    pub fn code(&self) -> [char; 2] {
        let show = |b: u8| if b == b'.' { ' ' } else { char::from(b) };
        if let Some([x, y]) = self.xy {
            return [show(x), show(y)];
        }
        if self.conflicted {
            return ['U', 'U'];
        }
        if self.ignored {
            return ['!', '!'];
        }
        let x = if self.staged { 'M' } else { ' ' };
        let y = if self.modified {
            'M'
        } else if self.untracked {
            '?'
        } else {
            ' '
        };
        if x == ' ' && y == '?' {
            return ['?', '?'];
        }
        [x, y]
    }

    /// One-character mark for the Brief view: `U` conflict, `M` unstaged
    /// changes, `+` staged changes, `?` untracked, `!` ignored.
    pub fn brief(&self) -> Option<char> {
        self.kind().map(|k| match k {
            GitKind::Conflicted => 'U',
            GitKind::Modified => 'M',
            GitKind::Staged => '+',
            GitKind::Untracked => '?',
            GitKind::Ignored => '!',
        })
    }
}

/// The branch line of the report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branch {
    /// Branch name, or `None` when HEAD is detached.
    pub head: Option<String>,
    /// Commit id of HEAD (`None` before the first commit).
    pub oid: Option<String>,
    /// Commits ahead of and behind the upstream, when there is one.
    pub ahead_behind: Option<(u64, u64)>,
}

impl Branch {
    /// `main`, `main ↑2↓1`, or `(detached 1a2b3c4)`.
    pub fn label(&self) -> String {
        let mut out = match (&self.head, &self.oid) {
            (Some(h), _) => h.clone(),
            (None, Some(oid)) => format!("(detached {})", oid.get(..7).unwrap_or(oid)),
            (None, None) => "(detached)".into(),
        };
        if let Some((a, b)) = self.ahead_behind {
            if a > 0 {
                out.push_str(&format!(" ↑{a}"));
            }
            if b > 0 {
                out.push_str(&format!(" ↓{b}"));
            }
        }
        out
    }
}

/// One path record of the report; paths are relative to the work-tree
/// root, `/`-separated, folders (whole untracked or ignored ones) ending
/// in `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The path as git printed it.
    pub path: Vec<u8>,
    /// The state.
    pub mark: GitMark,
    /// For renames and copies, the path it came from.
    pub orig: Option<Vec<u8>>,
}

/// A parsed `git status --porcelain=v2 -z --branch` report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Branch information.
    pub branch: Branch,
    /// Path records in output order.
    pub records: Vec<Record>,
}

/// Why a report could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

fn field<'a>(fields: &[&'a [u8]], i: usize, rec: &[u8]) -> Result<&'a [u8], ParseError> {
    fields.get(i).copied().ok_or_else(|| {
        ParseError(format!(
            "short record: {}",
            String::from_utf8_lossy(rec)
                .chars()
                .take(60)
                .collect::<String>()
        ))
    })
}

fn xy_of(code: &[u8]) -> Result<[u8; 2], ParseError> {
    match code {
        [x, y] => Ok([*x, *y]),
        _ => Err(ParseError(format!(
            "bad status code {:?}",
            String::from_utf8_lossy(code)
        ))),
    }
}

fn header(branch: &mut Branch, line: &[u8]) {
    let text = String::from_utf8_lossy(line);
    let mut parts = text.splitn(2, ' ');
    let key = parts.next().unwrap_or_default();
    let value = parts.next().unwrap_or_default().to_owned();
    match key {
        "branch.oid" if value != "(initial)" => branch.oid = Some(value),
        "branch.head" if value != "(detached)" => branch.head = Some(value),
        "branch.ab" => {
            let mut it = value.split(' ');
            let a = it.next().and_then(|s| s.strip_prefix('+')?.parse().ok());
            let b = it.next().and_then(|s| s.strip_prefix('-')?.parse().ok());
            if let (Some(a), Some(b)) = (a, b) {
                branch.ahead_behind = Some((a, b));
            }
        }
        _ => {}
    }
}

/// Parses NUL-separated porcelain v2 output. Unknown record types are
/// skipped (newer git versions may add some); malformed known ones are an
/// error.
pub fn parse(out: &[u8]) -> Result<Report, ParseError> {
    let mut report = Report::default();
    let mut recs = out.split(|&b| b == 0).peekable();
    while let Some(rec) = recs.next() {
        if rec.is_empty() {
            continue;
        }
        let (kind, rest) = (rec[0], rec.get(2..).unwrap_or_default());
        match kind {
            b'#' => header(&mut report.branch, rest),
            b'1' => {
                let f: Vec<&[u8]> = rest.splitn(8, |&b| b == b' ').collect();
                let xy = xy_of(field(&f, 0, rec)?)?;
                report.records.push(Record {
                    path: field(&f, 7, rec)?.to_vec(),
                    mark: GitMark::changed(xy, false),
                    orig: None,
                });
            }
            b'2' => {
                let f: Vec<&[u8]> = rest.splitn(9, |&b| b == b' ').collect();
                let xy = xy_of(field(&f, 0, rec)?)?;
                let path = field(&f, 8, rec)?.to_vec();
                let orig = recs
                    .next()
                    .filter(|o| !o.is_empty())
                    .ok_or_else(|| ParseError("rename without its source path".into()))?;
                report.records.push(Record {
                    path,
                    mark: GitMark::changed(xy, false),
                    orig: Some(orig.to_vec()),
                });
            }
            b'u' => {
                let f: Vec<&[u8]> = rest.splitn(10, |&b| b == b' ').collect();
                let xy = xy_of(field(&f, 0, rec)?)?;
                report.records.push(Record {
                    path: field(&f, 9, rec)?.to_vec(),
                    mark: GitMark::changed(xy, true),
                    orig: None,
                });
            }
            b'?' | b'!' => {
                if rest.is_empty() {
                    return Err(ParseError("record without a path".into()));
                }
                let mark = if kind == b'?' {
                    GitMark::untracked()
                } else {
                    GitMark::ignored()
                };
                report.records.push(Record {
                    path: rest.to_vec(),
                    mark,
                    orig: None,
                });
            }
            _ => {}
        }
    }
    Ok(report)
}

/// The marks of the entries of one folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirStatus {
    /// Branch information of the repository.
    pub branch: Branch,
    /// Records for the entry itself (files, submodules, whole folders).
    own: HashMap<OsString, GitMark>,
    /// Folders: the states of what is inside, summed up.
    sum: HashMap<OsString, GitMark>,
    /// A state the whole folder has (it lies inside an untracked or
    /// ignored folder).
    inherited: Option<GitMark>,
}

impl DirStatus {
    /// The marks for the folder `prefix` (its path from the work-tree root,
    /// `/`-separated, ending in `/`; empty for the root itself).
    pub fn from_report(report: &Report, prefix: &[u8]) -> DirStatus {
        let mut status = DirStatus {
            branch: report.branch.clone(),
            ..DirStatus::default()
        };
        for rec in &report.records {
            let path = rec.path.as_slice();
            if path.ends_with(b"/") && prefix.starts_with(path) {
                status.inherited = Some(rec.mark);
            } else if let Some(rest) = path.strip_prefix(prefix) {
                status.add(rest, &rec.mark);
            }
        }
        status
    }

    fn add(&mut self, rest: &[u8], mark: &GitMark) {
        let (first, deeper) = match rest.iter().position(|&b| b == b'/') {
            Some(i) => (&rest[..i], rest.len() > i + 1),
            None => (rest, false),
        };
        let Some(name) = (!first.is_empty()).then(|| os_bytes::name(first)).flatten() else {
            return;
        };
        if !deeper {
            self.own.insert(name, *mark);
        } else if !mark.ignored {
            self.sum.entry(name).or_default().absorb(mark);
        }
    }

    /// The mark of the entry called `name`, if it has one.
    pub fn mark(&self, name: &OsStr) -> Option<GitMark> {
        self.own
            .get(name)
            .or_else(|| self.sum.get(name))
            .copied()
            .or(self.inherited)
            .filter(|m| m.kind().is_some())
    }

    /// Whether no entry has a mark.
    pub fn is_empty(&self) -> bool {
        self.own.is_empty() && self.sum.is_empty() && self.inherited.is_none()
    }
}
