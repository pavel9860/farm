//! Syntax highlighting for the built-in editor. Unlike the viewer's
//! file-offset worker, this works on the in-memory lines: parser states are
//! saved every [`CHECKPOINT_ROWS`] rows, so drawing a window costs at most
//! one interval of parsing plus the window, and an edit only throws away
//! the states after it.

use crate::viewer::{MAX_LINE, SyntaxRole, detect_grammar, role_for_scope, syntax_set};
use std::collections::HashMap;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference};

pub use crate::viewer::CHECKPOINT_ROWS;

/// Roles for one row: `(byte offset in the row, role)` runs, each lasting
/// until the next entry.
pub type RowRuns = Vec<(usize, Option<SyntaxRole>)>;

#[derive(Clone)]
struct State {
    parse: ParseState,
    stack: ScopeStack,
}

/// Highlights rows of one buffer.
pub struct EditorHighlighter {
    syntax: &'static SyntaxReference,
    /// `checkpoints[k]` is the state before row `k * CHECKPOINT_ROWS`.
    checkpoints: Vec<State>,
    roles: HashMap<Scope, Option<SyntaxRole>>,
}

impl EditorHighlighter {
    /// A highlighter for a file called `name` whose first line is
    /// `first_line`, or `None` for plain text.
    pub fn for_file(name: &str, first_line: &str) -> Option<EditorHighlighter> {
        let set = syntax_set();
        let syntax = detect_grammar(set, name, first_line)?;
        let fresh = State {
            parse: ParseState::new(syntax),
            stack: ScopeStack::new(),
        };
        Some(EditorHighlighter {
            syntax,
            checkpoints: vec![fresh],
            roles: HashMap::new(),
        })
    }

    /// The grammar's name.
    pub fn name(&self) -> &str {
        &self.syntax.name
    }

    /// Forgets saved states that depend on rows from `row` on.
    pub fn invalidate(&mut self, row: usize) {
        self.checkpoints.truncate(row / CHECKPOINT_ROWS + 1);
    }

    fn role(&mut self, scope: Scope) -> Option<SyntaxRole> {
        *self
            .roles
            .entry(scope)
            .or_insert_with(|| role_for_scope(&scope.build_string()))
    }

    fn stack_role(&mut self, stack: &ScopeStack) -> Option<SyntaxRole> {
        let mut punct = None;
        for &scope in stack.as_slice().iter().rev() {
            match self.role(scope) {
                Some(SyntaxRole::Punctuation) => punct = punct.or(Some(SyntaxRole::Punctuation)),
                Some(role) => return Some(role),
                None => {}
            }
        }
        punct
    }

    /// Runs for rows `first..first + count` of `lines` (fewer at the end).
    pub fn rows(&mut self, lines: &[String], first: usize, count: usize) -> Vec<RowRuns> {
        let set = syntax_set();
        let last = (first + count).min(lines.len());
        if first >= last {
            return Vec::new();
        }
        // Fill checkpoints up to the one at or before `first`.
        let want = first / CHECKPOINT_ROWS;
        while self.checkpoints.len() <= want {
            let k = self.checkpoints.len() - 1;
            let mut state = self.checkpoints[k].clone();
            let from = k * CHECKPOINT_ROWS;
            for line in &lines[from..(from + CHECKPOINT_ROWS).min(lines.len())] {
                self.parse(&mut state, line, set, false);
            }
            self.checkpoints.push(state);
        }
        let mut state = self.checkpoints[want].clone();
        let mut out = Vec::with_capacity(last - first);
        for (row, line) in lines
            .iter()
            .enumerate()
            .take(last)
            .skip(want * CHECKPOINT_ROWS)
        {
            let runs = self.parse(&mut state, line, set, row >= first);
            if row >= first {
                out.push(runs);
            }
        }
        out
    }

    fn parse(
        &mut self,
        state: &mut State,
        line: &str,
        set: &syntect::parsing::SyntaxSet,
        want_runs: bool,
    ) -> RowRuns {
        if line.len() as u64 > MAX_LINE {
            return Vec::new();
        }
        let mut text = String::with_capacity(line.len() + 1);
        text.push_str(line);
        text.push('\n');
        let Ok(ops) = state.parse.parse_line(&text, set) else {
            return Vec::new();
        };
        let mut runs: RowRuns = Vec::new();
        let mut role = self.stack_role(&state.stack);
        let mut at = 0usize;
        for (i, op) in ops {
            let i = i.min(line.len());
            if want_runs && i > at && runs.last().is_none_or(|l| l.1 != role) {
                runs.push((at, role));
            }
            at = at.max(i);
            let _ = state.stack.apply(&op);
            role = self.stack_role(&state.stack);
        }
        if want_runs && at < line.len() && runs.last().is_none_or(|l| l.1 != role) {
            runs.push((at, role));
        }
        runs
    }
}

/// The role at byte offset `off` of a row with `runs`.
pub fn role_at(runs: &RowRuns, off: usize) -> Option<SyntaxRole> {
    let i = runs.partition_point(|(start, _)| *start <= off);
    i.checked_sub(1).and_then(|i| runs[i].1)
}
