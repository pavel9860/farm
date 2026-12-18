//! Frecency-ranked directory jumping (zoxide-style).
//!
//! Every visit adds 1 to a directory's rank and stamps its last-access
//! time. A directory's score is its rank weighted by how recently it was
//! used: ×4 within the last hour, ×2 within a day, ×½ within a week, ×¼
//! after that. When the ranks add up to more than [`MAX_TOTAL_RANK`] they
//! are all scaled down and directories whose rank falls below 1 are
//! forgotten ("aging"); the database is also capped at [`MAX_ENTRIES`]
//! directories, dropping the lowest scores (least recently used first on
//! ties). Directories that no longer
//! exist are removed lazily, by the caller, when a jump to them fails.
//!
//! Time is passed in as seconds since the Unix epoch so callers (and
//! tests) control the clock.
//!
//! Stored as `frecency.txt`: one directory per line,
//! `rank<TAB>last_access<TAB>escaped path`.

use crate::state::{escape_path, unescape_path};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// File name of the database inside the data directory.
pub const FILE_NAME: &str = "frecency.txt";

/// Most directories kept.
pub const MAX_ENTRIES: usize = 1000;

/// Total rank above which all ranks are aged.
pub const MAX_TOTAL_RANK: f64 = 10_000.0;

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stats {
    rank: f64,
    last: u64,
}

impl Stats {
    fn score(&self, now: u64) -> f64 {
        let age = now.saturating_sub(self.last);
        let weight = if age < HOUR {
            4.0
        } else if age < DAY {
            2.0
        } else if age < WEEK {
            0.5
        } else {
            0.25
        };
        self.rank * weight
    }
}

/// A ranked candidate returned by [`Frecency::query`].
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// The directory.
    pub path: PathBuf,
    /// Frecency score (own database plus any external score).
    pub score: f64,
    /// Whether the last query word matched inside the final path
    /// component; such matches rank above all others.
    pub in_last_component: bool,
}

/// The frecency database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frecency {
    entries: HashMap<PathBuf, Stats>,
}

impl Frecency {
    /// An empty database.
    pub fn new() -> Frecency {
        Frecency::default()
    }

    /// Number of directories known.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no directory is known.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The current score of `dir`, if known.
    pub fn score(&self, dir: &Path, now: u64) -> Option<f64> {
        self.entries.get(dir).map(|s| s.score(now))
    }

    /// Records a visit to `dir` at `now`, then ages and caps the database.
    pub fn visit(&mut self, dir: &Path, now: u64) {
        let stats = self.entries.entry(dir.to_path_buf()).or_insert(Stats {
            rank: 0.0,
            last: now,
        });
        stats.rank += 1.0;
        stats.last = stats.last.max(now);
        self.age(now);
    }

    /// Forgets `dir` (it was deleted or is unreachable).
    pub fn remove(&mut self, dir: &Path) {
        self.entries.remove(dir);
    }

    fn age(&mut self, now: u64) {
        let total: f64 = self.entries.values().map(|s| s.rank).sum();
        if total > MAX_TOTAL_RANK {
            let factor = 0.9 * MAX_TOTAL_RANK / total;
            for stats in self.entries.values_mut() {
                stats.rank *= factor;
            }
            self.entries.retain(|_, s| s.rank >= 1.0);
        }
        if self.entries.len() > MAX_ENTRIES {
            let mut by_score: Vec<(f64, u64, PathBuf)> = self
                .entries
                .iter()
                .map(|(p, s)| (s.score(now), s.last, p.clone()))
                .collect();
            by_score.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let excess = self.entries.len() - MAX_ENTRIES;
            for (_, _, path) in by_score.into_iter().take(excess) {
                self.entries.remove(&path);
            }
        }
    }

    /// Directories matching `query`, best first.
    ///
    /// The query is split into words; a directory matches when every word
    /// occurs in its path, in order, ignoring case (an empty query matches
    /// everything). Matches whose last word lies in the final path
    /// component come first, then higher scores, then shorter paths.
    /// `external` adds candidates from another source (zoxide) with their
    /// own scores; a directory in both gets the sum.
    pub fn query(&self, query: &str, external: &[(PathBuf, f64)], now: u64) -> Vec<Match> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut scores: HashMap<&Path, f64> = self
            .entries
            .iter()
            .map(|(p, s)| (p.as_path(), s.score(now)))
            .collect();
        for (path, score) in external {
            *scores.entry(path.as_path()).or_insert(0.0) += score.max(0.0);
        }
        let mut matches: Vec<Match> = scores
            .into_iter()
            .filter_map(|(path, score)| {
                let lower = path.to_string_lossy().to_lowercase();
                let in_last_component = match_words(&lower, &words)?;
                Some(Match {
                    path: path.to_path_buf(),
                    score,
                    in_last_component,
                })
            })
            .collect();
        matches.sort_by(compare_matches);
        matches
    }

    /// The database file content, sorted by path.
    pub fn to_text(&self) -> String {
        let mut rows: Vec<(&PathBuf, &Stats)> = self.entries.iter().collect();
        rows.sort_by(|a, b| a.0.cmp(b.0));
        let mut out = String::new();
        for (path, stats) in rows {
            if let Some(escaped) = escape_path(path) {
                out.push_str(&format!("{}\t{}\t{escaped}\n", stats.rank, stats.last));
            }
        }
        out
    }

    /// Parses [`to_text`](Self::to_text)'s format. Returns the database
    /// and the number of lines skipped as malformed (bad numbers, a
    /// non-positive rank, a relative path). Blank lines are ignored.
    pub fn from_text(text: &str) -> (Frecency, usize) {
        let mut db = Frecency::new();
        let mut skipped = 0;
        for line in text.lines().filter(|l| !l.is_empty()) {
            match parse_line(line) {
                Some((path, stats)) => {
                    db.entries.insert(path, stats);
                }
                None => skipped += 1,
            }
        }
        (db, skipped)
    }
}

fn parse_line(line: &str) -> Option<(PathBuf, Stats)> {
    let mut fields = line.splitn(3, '\t');
    let rank: f64 = fields.next()?.parse().ok()?;
    let last: u64 = fields.next()?.parse().ok()?;
    let path = unescape_path(fields.next()?)?;
    (rank.is_finite() && rank > 0.0 && path.is_absolute()).then_some((path, Stats { rank, last }))
}

fn compare_matches(a: &Match, b: &Match) -> Ordering {
    b.in_last_component
        .cmp(&a.in_last_component)
        .then_with(|| b.score.total_cmp(&a.score))
        .then_with(|| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
        .then_with(|| a.path.cmp(&b.path))
}

/// Whether `words` occur in `path` in order (both already lowercase).
/// `Some(true)` when the last word can be placed inside the final path
/// component, `Some(false)` when it matches only earlier, `None` when the
/// words don't match. An empty word list matches with `Some(false)`.
pub fn match_words(path: &str, words: &[String]) -> Option<bool> {
    let Some((last, init)) = words.split_last() else {
        return Some(false);
    };
    let mut pos = 0;
    for word in init {
        pos += path[pos..].find(word.as_str())? + word.len();
    }
    path[pos..].find(last.as_str())?;
    let trimmed = path.trim_end_matches(['/', '\\']);
    let component_start = trimmed.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let from = pos.max(component_start);
    Some(from <= trimmed.len() && trimmed[from..].contains(last.as_str()))
}

/// Parses the output of `zoxide query --list --score`: one
/// `<score> <path>` pair per line, leading spaces allowed. Lines that
/// don't parse, or whose path is not absolute, are skipped.
pub fn parse_zoxide_scores(output: &[u8]) -> Vec<(PathBuf, f64)> {
    output
        .split(|b| *b == b'\n')
        .filter_map(|line| {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let start = line.iter().position(|b| !b.is_ascii_whitespace())?;
            let line = &line[start..];
            let split = line.iter().position(u8::is_ascii_whitespace)?;
            let score: f64 = std::str::from_utf8(&line[..split]).ok()?.parse().ok()?;
            let rest = &line[split..];
            let path_start = rest.iter().position(|b| !b.is_ascii_whitespace())?;
            let path = crate::state::path_from_bytes(rest[path_start..].to_vec())?;
            (score.is_finite() && path.is_absolute()).then_some((path, score))
        })
        .collect()
}

/// A `z` command typed on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZCommand {
    /// `z <words>`: jump to the best match.
    Jump(String),
    /// `z <path>` where the argument is plainly a path (`-`, `..`, `~`,
    /// or starting with `/`, `./`, `../`, `~/`): change to it like `cd`.
    ChangeDir(String),
    /// `zi [words]`: open the interactive jump box with `words`.
    Interactive(String),
}

/// Recognizes `z ...` and `zi ...` command lines; anything else is
/// `None`. A bare `z` is not recognized (the shell may have its own).
pub fn parse_z(line: &str) -> Option<ZCommand> {
    let line = line.trim();
    let (cmd, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    match cmd {
        "zi" => Some(ZCommand::Interactive(rest.to_owned())),
        "z" if rest.is_empty() => None,
        "z" if is_path_like(rest) => Some(ZCommand::ChangeDir(rest.to_owned())),
        "z" => Some(ZCommand::Jump(rest.to_owned())),
        _ => None,
    }
}

fn is_path_like(arg: &str) -> bool {
    matches!(arg, "-" | ".." | "~" | ".")
        || ["/", "./", "../", "~/"].iter().any(|p| arg.starts_with(p))
        || (cfg!(windows) && Path::new(arg).is_absolute())
}
