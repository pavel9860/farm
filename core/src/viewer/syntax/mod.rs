//! Syntax highlighting for the viewer, computed on a worker thread.
//!
//! Highlighting is a pure function of the rows on screen: rendering looks
//! the visible rows up in a bounded cache and never parses anything
//! itself, so a frame costs the same with highlighting on or off. Rows
//! not in the cache are drawn plain and requested from the worker, which
//! answers within a bounded amount of work:
//!
//! - The parser state is saved every [`CHECKPOINT_ROWS`] rows (at most
//!   [`MAX_CHECKPOINTS`] are kept, thinned evenly when full), plus the
//!   state after the last row parsed, so scrolling costs one row and a
//!   jump back costs at most a checkpoint interval.
//! - A row further than [`MAX_CATCHUP`] bytes past the nearest saved
//!   state is parsed from a fresh state started [`RESYNC_BYTES`] before
//!   it, so jumping to the end of a 1 GB file parses kilobytes, not the
//!   file. Constructs spanning more than that (a comment opened megabytes
//!   earlier) may then be coloured wrongly.
//! - Rows longer than [`MAX_LINE`] bytes are left plain and leave the
//!   parser state alone; a file whose first rows are that long (minified
//!   code) is not highlighted at all.
//! - A newer request (the user scrolled on) interrupts the current one.

mod scopes;
mod worker;

pub use scopes::role_for_scope;
pub(crate) use scopes::{detect, syntax_set};

use super::lines::TextFormat;
use super::source::Source;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

/// Rows between saved parser states.
pub const CHECKPOINT_ROWS: usize = 128;
/// Most parser states kept; when full every second one is dropped.
pub const MAX_CHECKPOINTS: usize = 512;
/// Furthest the worker parses forward from a saved state to reach a row.
pub const MAX_CATCHUP: u64 = 256 * 1024;
/// How far before a far-away row a fresh parse starts.
pub const RESYNC_BYTES: u64 = 32 * 1024;
/// Rows longer than this many bytes are not highlighted.
pub const MAX_LINE: u64 = 4096;
/// Highlighted rows kept for rendering.
const CACHE_ROWS: usize = 4096;

/// What a stretch of text is, independent of colours; the UI maps roles
/// onto the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxRole {
    /// Comments.
    Comment,
    /// String and character literals.
    String,
    /// Escape sequences inside literals.
    Escape,
    /// Numeric literals.
    Number,
    /// Language constants (`true`, `None`, `self`).
    Constant,
    /// Keywords and storage words (`fn`, `if`, `static`).
    Keyword,
    /// Operators.
    Operator,
    /// Function names at definition or call.
    Function,
    /// Type, class and other declared names.
    Type,
    /// Markup tag names.
    Tag,
    /// Markup attribute names.
    Attribute,
    /// Headings and sections.
    Heading,
    /// Added lines (diffs).
    Inserted,
    /// Removed lines (diffs).
    Deleted,
    /// Syntax errors flagged by the grammar.
    Invalid,
    /// Punctuation outside literals and comments.
    Punctuation,
}

/// The roles of one logical row as runs: each entry gives the file offset
/// where a run starts and its role (`None` for plain text) up to the next
/// entry or the end of the row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineRoles {
    runs: Vec<(u64, Option<SyntaxRole>)>,
}

impl LineRoles {
    /// The role of the character starting at file offset `off`.
    pub fn role_at(&self, off: u64) -> Option<SyntaxRole> {
        let i = self.runs.partition_point(|(start, _)| *start <= off);
        i.checked_sub(1).and_then(|i| self.runs[i].1)
    }

    fn push(&mut self, off: u64, role: Option<SyntaxRole>) {
        match self.runs.last_mut() {
            Some(last) if last.1 == role => {}
            Some(last) if last.0 == off => last.1 = role,
            _ => self.runs.push((off, role)),
        }
    }
}

/// Whether highlighting is on and what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntaxStatus {
    /// Switched off.
    Off,
    /// The grammar is being chosen.
    Loading,
    /// Highlighting with this grammar.
    Active(String),
    /// Shown plain, for this reason ("plain text", "file too large",
    /// "long lines", or an error).
    Plain(String),
}

/// Counters of the worker's work, for tests and diagnostics.
#[derive(Debug, Default)]
pub struct SyntaxStats {
    /// Bytes of rows run through the parser so far.
    pub bytes_parsed: AtomicU64,
    /// Parser states currently saved.
    pub checkpoints: AtomicU64,
}

/// A request for the roles of `rows` (logical row starts, ascending) of a
/// file now `len` bytes long. `generation` lets a newer request interrupt.
struct Request {
    generation: u64,
    len: u64,
    rows: Vec<u64>,
    /// Rows after the last of `rows` to return too (read-ahead).
    extra: usize,
}

/// What the worker sends back.
enum Reply {
    /// The grammar was found.
    Ready(String),
    /// The file is shown plain; the worker has stopped.
    Plain(String),
    /// Roles of requested rows.
    Rows(Vec<(u64, LineRoles)>),
}

/// The rendering side of highlighting: the row cache and the channel to
/// the worker. Dropping it stops the worker.
pub(super) struct Highlighter {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    generation: Arc<AtomicU64>,
    stats: Arc<SyntaxStats>,
    cache: HashMap<u64, Arc<LineRoles>>,
    order: VecDeque<u64>,
    last_request: Vec<u64>,
    status: SyntaxStatus,
    len: u64,
    cap: u64,
}

impl Highlighter {
    /// Starts a worker for the file behind `src`, called `name`.
    pub(super) fn start(src: &Source, fmt: TextFormat, name: String) -> io::Result<Highlighter> {
        let (requests, req_rx) = mpsc::channel();
        let (reply_tx, replies) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let stats = Arc::new(SyntaxStats::default());
        let job = worker::Worker::new(
            src.try_clone()?,
            fmt,
            Arc::clone(&generation),
            Arc::clone(&stats),
        );
        std::thread::Builder::new()
            .name("farm-syntax".into())
            .spawn(move || job.run(&name, &req_rx, &reply_tx))?;
        Ok(Highlighter {
            requests,
            replies,
            generation,
            stats,
            cache: HashMap::new(),
            order: VecDeque::new(),
            last_request: Vec::new(),
            status: SyntaxStatus::Loading,
            len: src.len(),
            cap: fmt.cap,
        })
    }

    /// Current status.
    pub(super) fn status(&self) -> &SyntaxStatus {
        &self.status
    }

    /// The worker's counters.
    pub(super) fn stats(&self) -> &SyntaxStats {
        &self.stats
    }

    /// Whether rows can still get roles.
    fn live(&self) -> bool {
        matches!(self.status, SyntaxStatus::Loading | SyntaxStatus::Active(_))
    }

    /// The cached roles of the row starting at `row`.
    pub(super) fn roles(&self, row: u64) -> Option<Arc<LineRoles>> {
        self.cache.get(&row).cloned()
    }

    /// Asks for the roles of the rows shown and `extra` rows below them,
    /// unless the rows shown are all cached or were just asked for.
    pub(super) fn want(&mut self, rows: &[u64], extra: usize) {
        if !self.live() || rows.iter().all(|r| self.cache.contains_key(r)) {
            return;
        }
        if rows == self.last_request.as_slice() {
            return;
        }
        self.last_request = rows.to_vec();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let request = Request {
            generation,
            len: self.len,
            rows: rows.to_vec(),
            extra,
        };
        if self.requests.send(request).is_err() {
            self.status = SyntaxStatus::Plain("highlighter stopped".into());
        }
    }

    /// The file is now `len` bytes long: rows near the old end may have
    /// changed, so their roles are dropped.
    pub(super) fn set_len(&mut self, len: u64) {
        if len == self.len {
            return;
        }
        let keep_below = self.len.min(len).saturating_sub(2 * self.cap);
        self.cache.retain(|&row, _| row < keep_below);
        self.order.retain(|&row| row < keep_below);
        self.last_request.clear();
        self.len = len;
    }

    /// Takes what the worker sent. Returns whether anything changed.
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.replies.try_recv() {
                Ok(Reply::Ready(name)) => self.status = SyntaxStatus::Active(name),
                Ok(Reply::Plain(why)) => self.status = SyntaxStatus::Plain(why),
                Ok(Reply::Rows(rows)) => {
                    for (row, roles) in rows {
                        self.insert(row, roles);
                    }
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    if self.live() {
                        self.status = SyntaxStatus::Plain("highlighter stopped".into());
                        changed = true;
                    }
                    return changed;
                }
            }
            changed = true;
        }
    }

    fn insert(&mut self, row: u64, roles: LineRoles) {
        if self.cache.insert(row, Arc::new(roles)).is_none() {
            self.order.push_back(row);
        }
        while self.order.len() > CACHE_ROWS {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_lookup() {
        let mut roles = LineRoles::default();
        roles.push(10, None);
        roles.push(12, Some(SyntaxRole::Keyword));
        roles.push(12, Some(SyntaxRole::String));
        roles.push(15, Some(SyntaxRole::String));
        roles.push(20, None);
        assert_eq!(roles.role_at(5), None);
        assert_eq!(roles.role_at(11), None);
        assert_eq!(roles.role_at(12), Some(SyntaxRole::String));
        assert_eq!(roles.role_at(19), Some(SyntaxRole::String));
        assert_eq!(roles.role_at(25), None);
        assert_eq!(roles.runs.len(), 3);
    }
}
