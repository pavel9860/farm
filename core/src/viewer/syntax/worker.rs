//! The highlighting worker: parses rows with saved parser states (see the
//! module docs of [`super`] for the bounds).

use super::scopes::{self, RoleCache};
use super::{
    CHECKPOINT_ROWS, LineRoles, MAX_CATCHUP, MAX_CHECKPOINTS, MAX_LINE, RESYNC_BYTES, Reply,
    Request, SyntaxStats,
};
use crate::viewer::Encoding;
use crate::viewer::lines::{Lines, RowBounds, TextFormat};
use crate::viewer::render;
use crate::viewer::source::Source;
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};

/// Rows parsed between checks for a newer request.
const CHECK_EVERY: usize = 32;
/// Rows inspected at start for minified content.
const SNIFF_ROWS: usize = 8;

/// Parser state before a row.
#[derive(Clone)]
struct State {
    parse: ParseState,
    stack: ScopeStack,
}

pub(super) struct Worker {
    src: Source,
    fmt: TextFormat,
    generation: Arc<AtomicU64>,
    stats: Arc<SyntaxStats>,
    checkpoints: BTreeMap<u64, State>,
    /// The state after the last row parsed, at the next row's start.
    hot: Option<(u64, State)>,
    since_checkpoint: usize,
    roles: RoleCache,
}

impl Worker {
    pub(super) fn new(
        src: Source,
        fmt: TextFormat,
        generation: Arc<AtomicU64>,
        stats: Arc<SyntaxStats>,
    ) -> Worker {
        Worker {
            src,
            fmt,
            generation,
            stats,
            checkpoints: BTreeMap::new(),
            hot: None,
            since_checkpoint: 0,
            roles: RoleCache::default(),
        }
    }

    fn lines(&mut self) -> Lines<'_> {
        Lines {
            src: &mut self.src,
            fmt: self.fmt,
        }
    }

    /// Picks the grammar, then answers requests until the viewer goes away.
    pub(super) fn run(mut self, name: &str, requests: &Receiver<Request>, replies: &Sender<Reply>) {
        let set = scopes::syntax_set();
        let first = self.first_line().unwrap_or_default();
        let Some(syntax) = scopes::detect(set, name, &first) else {
            let _ = replies.send(Reply::Plain("plain text".into()));
            return;
        };
        match self.has_long_rows() {
            Ok(false) => {}
            Ok(true) => {
                let _ = replies.send(Reply::Plain("long lines".into()));
                return;
            }
            Err(err) => {
                let _ = replies.send(Reply::Plain(err.to_string()));
                return;
            }
        }
        let fresh = State {
            parse: ParseState::new(syntax),
            stack: ScopeStack::new(),
        };
        if replies.send(Reply::Ready(syntax.name.clone())).is_err() {
            return;
        }
        while let Ok(mut request) = requests.recv() {
            while let Ok(newer) = requests.try_recv() {
                request = newer;
            }
            self.set_len(request.len);
            match self.serve(&request, set, &fresh) {
                Ok(rows) if rows.is_empty() => {}
                Ok(rows) => {
                    if replies.send(Reply::Rows(rows)).is_err() {
                        return;
                    }
                }
                Err(err) => {
                    let _ = replies.send(Reply::Plain(err.to_string()));
                    return;
                }
            }
        }
    }

    /// Text of the first row, for `#!` and `<?xml` detection.
    fn first_line(&mut self) -> io::Result<String> {
        let ds = self.fmt.ds;
        let bounds = self.lines().row_bounds(ds)?;
        let end = bounds.content_end.min(ds + MAX_LINE);
        let (text, _) = self.decode(ds, end)?;
        Ok(text)
    }

    /// Whether one of the first rows is longer than [`MAX_LINE`].
    fn has_long_rows(&mut self) -> io::Result<bool> {
        let len = self.src.len();
        let mut pos = self.fmt.ds;
        for _ in 0..SNIFF_ROWS {
            if pos >= len {
                break;
            }
            let bounds = self.lines().row_bounds(pos)?;
            if bounds.content_end - pos > MAX_LINE {
                return Ok(true);
            }
            if bounds.next <= pos {
                break;
            }
            pos = bounds.next;
        }
        Ok(false)
    }

    /// Takes a new file length: saved states near the old end are dropped.
    fn set_len(&mut self, len: u64) {
        let old = self.src.len();
        if len == old {
            return;
        }
        self.src.set_len(len);
        let keep_below = old.min(len).saturating_sub(2 * self.fmt.cap);
        self.checkpoints.retain(|&k, _| k < keep_below);
        if self.hot.as_ref().is_some_and(|(k, _)| *k >= keep_below) {
            self.hot = None;
        }
        self.publish_checkpoints();
    }

    fn publish_checkpoints(&self) {
        self.stats
            .checkpoints
            .store(self.checkpoints.len() as u64, Ordering::Relaxed);
    }

    /// The row to start parsing at and the state there, to reach `target`.
    fn start_for(&mut self, target: u64, fresh: &State) -> io::Result<(u64, State)> {
        let saved = self.checkpoints.range(..=target).next_back();
        let hot = self.hot.as_ref().filter(|(k, _)| *k <= target);
        let best = match (saved, hot) {
            (Some(s), Some(h)) if h.0 >= *s.0 => Some((h.0, &h.1, true)),
            (Some(s), _) => Some((*s.0, s.1, false)),
            (None, Some(h)) => Some((h.0, &h.1, true)),
            (None, None) => None,
        };
        if let Some((at, state, from_hot)) = best
            && target - at <= MAX_CATCHUP
        {
            let state = state.clone();
            if !from_hot {
                self.since_checkpoint = 0;
            }
            return Ok((at, state));
        }
        self.since_checkpoint = 0;
        let ds = self.fmt.ds;
        if target <= ds + RESYNC_BYTES {
            return Ok((ds, fresh.clone()));
        }
        let start = self.lines().start_at_or_before(target - RESYNC_BYTES)?;
        Ok((start.max(ds), fresh.clone()))
    }

    fn save(&mut self, at: u64, state: &State) {
        self.checkpoints.insert(at, state.clone());
        if self.checkpoints.len() > MAX_CHECKPOINTS {
            let drop: Vec<u64> = self
                .checkpoints
                .keys()
                .skip(1)
                .step_by(2)
                .copied()
                .collect();
            for k in drop {
                self.checkpoints.remove(&k);
            }
        }
        self.publish_checkpoints();
    }

    fn serve(
        &mut self,
        request: &Request,
        set: &SyntaxSet,
        fresh: &State,
    ) -> io::Result<Vec<(u64, LineRoles)>> {
        let mut rows = request.rows.clone();
        rows.sort_unstable();
        rows.dedup();
        let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
            return Ok(Vec::new());
        };
        let wanted: HashSet<u64> = rows.iter().copied().collect();
        let len = self.src.len();
        let (mut pos, mut state) = self.start_for(first, fresh)?;
        let mut out = Vec::new();
        let mut n = 0usize;
        let mut after = 0usize;
        while pos < len {
            if pos > last {
                if after == request.extra {
                    break;
                }
                after += 1;
            }
            if n.is_multiple_of(CHECK_EVERY)
                && n > 0
                && self.generation.load(Ordering::Relaxed) != request.generation
            {
                break;
            }
            n += 1;
            if self.since_checkpoint >= CHECKPOINT_ROWS {
                self.save(pos, &state);
                self.since_checkpoint = 0;
            }
            let bounds = self.lines().row_bounds(pos)?;
            let roles = self.parse_row(pos, bounds, &mut state, set, fresh)?;
            self.since_checkpoint += 1;
            if wanted.contains(&pos) || pos > last {
                out.push((pos, roles));
            }
            if bounds.next <= pos {
                break;
            }
            pos = bounds.next;
        }
        self.hot = Some((pos, state));
        Ok(out)
    }

    /// Decodes `[start, end)` into text plus the file offset of every byte
    /// of the text.
    fn decode(&mut self, start: u64, end: u64) -> io::Result<(String, Vec<u64>)> {
        let bytes = self.src.read(start, end)?;
        let mut text = String::with_capacity(bytes.len());
        let mut offs = Vec::with_capacity(bytes.len());
        let mut push = |off: u64, c: char| {
            let before = text.len();
            text.push(c);
            offs.resize(offs.len() + (text.len() - before), off);
            true
        };
        match self.fmt.enc {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                render::decode_utf8(&bytes, start, &mut push);
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                render::decode_utf16(self.fmt.enc == Encoding::Utf16Be, &bytes, start, &mut push);
            }
        }
        Ok((text, offs))
    }

    fn parse_row(
        &mut self,
        pos: u64,
        bounds: RowBounds,
        state: &mut State,
        set: &SyntaxSet,
        fresh: &State,
    ) -> io::Result<LineRoles> {
        let mut end = bounds.content_end;
        if end - pos > MAX_LINE {
            return Ok(LineRoles::default());
        }
        let unit = self.fmt.unit();
        if bounds.next > end && end - pos >= unit {
            let tail = self.src.read(end - unit, end)?;
            if self.fmt.unit_at(&tail, 0) == Some(0x0D) {
                end -= unit;
            }
        }
        let (mut text, offs) = self.decode(pos, end)?;
        self.stats
            .bytes_parsed
            .fetch_add(bounds.next - pos, Ordering::Relaxed);
        let len = text.len();
        text.push('\n');
        let ops = match state.parse.parse_line(&text, set) {
            Ok(ops) => ops,
            Err(_) => {
                *state = fresh.clone();
                return Ok(LineRoles::default());
            }
        };
        let mut roles = LineRoles::default();
        let mut role = self.roles.stack_role(&state.stack);
        let mut at = 0usize;
        for (i, op) in ops {
            let i = i.min(len);
            if i > at {
                roles.push(offs[at], role);
                at = i;
            }
            let _ = state.stack.apply(&op);
            role = self.roles.stack_role(&state.stack);
        }
        if at < len {
            roles.push(offs[at], role);
        }
        Ok(roles)
    }
}
