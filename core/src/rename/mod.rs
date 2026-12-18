//! Batch renaming: the multi-rename tool and editor-driven bulk rename.
//!
//! A batch is planned first ([`plan`], [`plan_names`]): every source gets
//! a new name and the plan lists every [`Problem`] found. Only a plan
//! without blocking problems is applied ([`apply`]), which renames in an
//! order that resolves chains and swaps, never replaces an existing entry
//! and rolls back on failure.

mod apply;
mod editor;
mod template;

pub use apply::{ApplyError, apply, rename_all};
pub use editor::{EditError, names_to_text, parse_edited};

use crate::fileops::NAME_MAX;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use template::{Subject, Transform};

/// Case conversion applied to a generated name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaseChange {
    /// Leave as generated.
    #[default]
    Keep,
    /// all lower case.
    Lower,
    /// ALL UPPER CASE.
    Upper,
    /// First Letter Of Each Word Upper Case, the rest lower.
    Title,
}

/// How the multi-rename tool builds new names.
///
/// The template is expanded first. Its placeholders are `[N]` (name
/// without extension), `[N2-5]` (its characters 2 to 5; also `[N3]` and
/// `[N2-]`), `[E]` (extension), `[C]` (counter), `[C:3]` (counter
/// zero-padded to 3 digits), `[Y]` `[M]` `[D]` (modification date) and
/// `[P]` (parent folder name); everything else is literal text. An empty
/// `[E]` swallows a dot right before it, so `[N].[E]` keeps `README` as
/// it is. Directories have no extension. Then every match of `search` is
/// replaced by `replace` (with `$1`/`${name}` capture references when
/// `regex` is set), and finally `case` is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameRule {
    /// Name template.
    pub template: String,
    /// Text or pattern to find; empty disables search and replace.
    pub search: String,
    /// Replacement for each match.
    pub replace: String,
    /// `search` is a regular expression.
    pub regex: bool,
    /// Matching is case sensitive.
    pub case_sensitive: bool,
    /// Case conversion of the result.
    pub case: CaseChange,
    /// Counter value of the first item.
    pub counter_start: u64,
    /// Counter increment per item.
    pub counter_step: u64,
}

impl Default for RenameRule {
    fn default() -> Self {
        RenameRule {
            template: "[N].[E]".into(),
            search: String::new(),
            replace: String::new(),
            regex: false,
            case_sensitive: false,
            case: CaseChange::Keep,
            counter_start: 1,
            counter_step: 1,
        }
    }
}

/// A calendar date, for the `[Y]`, `[M]` and `[D]` placeholders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    /// Year, e.g. 2026.
    pub year: i32,
    /// Month, 1–12.
    pub month: u8,
    /// Day of the month, 1–31.
    pub day: u8,
}

impl Date {
    /// The date of `time` in a zone `utc_offset_secs` east of UTC.
    pub fn from_time(time: SystemTime, utc_offset_secs: i64) -> Option<Date> {
        let secs = match time.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).ok()?,
            Err(e) => -i64::try_from(e.duration().as_secs()).ok()?,
        };
        let days = secs.checked_add(utc_offset_secs)?.div_euclid(86_400);
        // Howard Hinnant's days-to-civil algorithm.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Some(Date {
            year: i32::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
        })
    }
}

/// An entry to rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameSource {
    /// Current path.
    pub path: PathBuf,
    /// Directories have no extension.
    pub is_dir: bool,
    /// Modification date for `[Y]` `[M]` `[D]`.
    pub date: Option<Date>,
}

impl RenameSource {
    /// Reads `path`'s metadata (without following a symlink); the date is
    /// taken in UTC.
    pub fn from_path(path: &Path) -> io::Result<RenameSource> {
        let meta = fs::symlink_metadata(path)?;
        Ok(RenameSource {
            path: path.to_path_buf(),
            is_dir: meta.is_dir(),
            date: meta.modified().ok().and_then(|t| Date::from_time(t, 0)),
        })
    }
}

/// What is wrong with one item of a plan, or with the rule itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// The new name is empty.
    Empty,
    /// The new name is `.` or `..`.
    Reserved,
    /// The new name contains a path separator (or a character the
    /// platform forbids in names).
    BadCharacter,
    /// The new name is longer than filesystems allow.
    TooLong,
    /// The current name is not valid Unicode, so no name can be generated
    /// from it; the item is skipped. Not blocking.
    NotUnicode,
    /// Another item of the batch gets the same name; its index.
    Duplicate(usize),
    /// An entry outside the batch already has the new name.
    Exists,
    /// The name does not change; the item is skipped. Not blocking.
    Unchanged,
    /// The search pattern does not compile (applies to the whole batch).
    BadPattern(String),
}

impl ProblemKind {
    /// Whether this problem prevents applying the plan.
    pub fn is_blocking(&self) -> bool {
        !matches!(self, ProblemKind::Unchanged | ProblemKind::NotUnicode)
    }

    /// A short description for display.
    pub fn describe(&self) -> String {
        match self {
            ProblemKind::Empty => "empty name".into(),
            ProblemKind::Reserved => "\".\" and \"..\" are reserved".into(),
            ProblemKind::BadCharacter => "contains a character not allowed in names".into(),
            ProblemKind::TooLong => "name too long".into(),
            ProblemKind::NotUnicode => "skipped: name is not valid Unicode".into(),
            ProblemKind::Duplicate(other) => format!("same new name as item {}", other + 1),
            ProblemKind::Exists => "an entry with that name exists".into(),
            ProblemKind::Unchanged => "unchanged".into(),
            ProblemKind::BadPattern(err) => format!("bad pattern: {err}"),
        }
    }
}

/// A problem found while planning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Index into [`RenamePlan::items`]; `None` for the whole batch.
    pub index: Option<usize>,
    /// What is wrong.
    pub kind: ProblemKind,
}

/// The outcome of planning a batch: one item per source, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenamePlan {
    /// Each source path with its new file name (same directory).
    pub items: Vec<(PathBuf, OsString)>,
    /// Everything found wrong, including non-blocking
    /// [`ProblemKind::Unchanged`] notes.
    pub problems: Vec<Problem>,
}

impl RenamePlan {
    /// Whether any problem prevents applying the plan.
    pub fn is_blocked(&self) -> bool {
        self.problems.iter().any(|p| p.kind.is_blocking())
    }

    /// Number of blocking problems.
    pub fn blocking_count(&self) -> usize {
        self.problems
            .iter()
            .filter(|p| p.kind.is_blocking())
            .count()
    }

    /// The renames that actually change a name, as `(from, to)` paths.
    pub fn changes(&self) -> impl Iterator<Item = (&Path, PathBuf)> {
        self.items
            .iter()
            .filter(|(from, name)| from.file_name() != Some(name.as_os_str()))
            .map(|(from, name)| (from.as_path(), from.with_file_name(name)))
    }

    /// The first problem of item `index`, blocking ones first.
    pub fn problem_of(&self, index: usize) -> Option<&ProblemKind> {
        let mut of_item = self.problems.iter().filter(|p| p.index == Some(index));
        let first = of_item.clone().find(|p| p.kind.is_blocking());
        first.or_else(|| of_item.next()).map(|p| &p.kind)
    }
}

/// Plans renaming `sources` by `rule`, checking existing names on disk.
pub fn plan(sources: &[RenameSource], rule: &RenameRule) -> RenamePlan {
    plan_with(sources, rule, &exists_on_disk)
}

/// [`plan`] with a caller-supplied test of whether a target name is taken
/// by an entry outside the batch: `exists(source, target)`.
pub fn plan_with(
    sources: &[RenameSource],
    rule: &RenameRule,
    exists: &dyn Fn(&RenameSource, &Path) -> bool,
) -> RenamePlan {
    let transform = match Transform::new(rule) {
        Ok(t) => t,
        Err(err) => {
            let items = sources
                .iter()
                .map(|s| (s.path.clone(), file_name(&s.path).to_os_string()))
                .collect();
            return RenamePlan {
                items,
                problems: vec![Problem {
                    index: None,
                    kind: ProblemKind::BadPattern(err),
                }],
            };
        }
    };
    let mut not_unicode = Vec::new();
    let names: Vec<OsString> = sources
        .iter()
        .enumerate()
        .map(|(i, source)| {
            let current = file_name(&source.path);
            let Some(name) = current.to_str() else {
                not_unicode.push(i);
                return current.to_os_string();
            };
            let parent = source
                .path
                .parent()
                .and_then(Path::file_name)
                .map(|p| p.to_string_lossy())
                .unwrap_or_default();
            let subject = Subject {
                name,
                is_dir: source.is_dir,
                parent: &parent,
                date: source.date,
                counter: transform.counter(i),
            };
            OsString::from(transform.apply(&subject))
        })
        .collect();
    let mut plan = plan_names(sources, names, exists);
    for problem in &mut plan.problems {
        if problem.kind == ProblemKind::Unchanged
            && problem.index.is_some_and(|i| not_unicode.contains(&i))
        {
            problem.kind = ProblemKind::NotUnicode;
        }
    }
    plan
}

/// Plans renaming each source to the corresponding name of `new_names`
/// (as edited by the user); extra or missing names are ignored.
pub fn plan_names(
    sources: &[RenameSource],
    new_names: Vec<OsString>,
    exists: &dyn Fn(&RenameSource, &Path) -> bool,
) -> RenamePlan {
    let items: Vec<(PathBuf, OsString)> = sources
        .iter()
        .map(|s| s.path.clone())
        .zip(new_names)
        .collect();
    let mut problems = Vec::new();
    let mut push = |index: usize, kind| {
        problems.push(Problem {
            index: Some(index),
            kind,
        })
    };
    let source_keys: HashSet<PathBuf> = items.iter().map(|(from, _)| fold(from)).collect();
    let mut targets: HashMap<PathBuf, usize> = HashMap::new();
    for (i, (from, name)) in items.iter().enumerate() {
        if let Some(kind) = name_problem(name) {
            push(i, kind);
            continue;
        }
        let target = from.with_file_name(name);
        let key = fold(&target);
        if let Some(&first) = targets.get(&key) {
            push(first, ProblemKind::Duplicate(i));
            push(i, ProblemKind::Duplicate(first));
            continue;
        }
        targets.insert(key.clone(), i);
        if from.file_name() == Some(name.as_os_str()) {
            push(i, ProblemKind::Unchanged);
        } else if !source_keys.contains(&key) && exists(&sources[i], &target) {
            push(i, ProblemKind::Exists);
        }
    }
    RenamePlan { items, problems }
}

fn file_name(path: &Path) -> &OsStr {
    path.file_name().unwrap_or(path.as_os_str())
}

fn name_problem(name: &OsStr) -> Option<ProblemKind> {
    if name.is_empty() {
        return Some(ProblemKind::Empty);
    }
    if name == "." || name == ".." {
        return Some(ProblemKind::Reserved);
    }
    let bytes = name.as_encoded_bytes();
    let forbidden = |b: u8| b == 0 || std::path::is_separator(char::from(b));
    #[cfg(windows)]
    let forbidden = |b: u8| forbidden(b) || b"<>:\"|?*".contains(&b) || b < 0x20;
    if bytes.iter().any(|&b| forbidden(b)) {
        return Some(ProblemKind::BadCharacter);
    }
    (bytes.len() > NAME_MAX).then_some(ProblemKind::TooLong)
}

/// The key two paths collide under: exact on case-sensitive platforms,
/// case-folded where the usual filesystems fold case.
pub(crate) fn fold(path: &Path) -> PathBuf {
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

/// True if `target` exists and is not `source` itself under another
/// spelling (a case-only rename on a case-folding filesystem).
fn exists_on_disk(source: &RenameSource, target: &Path) -> bool {
    match fs::symlink_metadata(target) {
        Ok(meta) => !same_identity(&source.path, &meta),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

#[cfg(unix)]
fn same_identity(path: &Path, other: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.dev() == other.dev() && m.ino() == other.ino())
}

#[cfg(not(unix))]
fn same_identity(_: &Path, _: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates_follow_the_civil_calendar() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        let d = Date::from_time(at(0), 0).unwrap();
        assert_eq!((d.year, d.month, d.day), (1970, 1, 1));
        // 2024-02-29T23:30:00Z, and the next day one hour east.
        let leap = at(1_709_249_400);
        let d = Date::from_time(leap, 0).unwrap();
        assert_eq!((d.year, d.month, d.day), (2024, 2, 29));
        let d = Date::from_time(leap, 3600).unwrap();
        assert_eq!((d.year, d.month, d.day), (2024, 3, 1));
    }
}
