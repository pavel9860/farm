//! Far-style file masks: the one wildcard matcher used by panels, find,
//! selection and associations.
//!
//! Syntax of a mask list:
//! - patterns are separated by `,` or `;`; whitespace around each pattern
//!   is ignored;
//! - `*` matches any run of characters (including none), `?` exactly one;
//! - `[...]` matches one character from a class of single characters and
//!   ranges (`[a-z]`, `[abc]`, `[c,x-z]`); a leading `!` or `^` negates it;
//!   a `]` directly after the opening bracket (or the negation) is
//!   literal, and `,` inside a class separates items, as in Far;
//! - a pattern in double quotes may contain separators and spaces;
//! - everything after a single top-level `|` is an exclusion list: a name
//!   matches when it matches an include pattern and no exclusion pattern.
//!   An empty include part (`|*.bak`) means "everything".
//!
//! There is no implicit extension handling: `*.*` requires a dot and `*`
//! matches every name. Matching is case-insensitive unless the mask was
//! built with [`Mask::case_sensitive`]. The matcher is iterative (single
//! star backtrack point), so it runs in O(pattern × name) time even on
//! adversarial input.

use std::ffi::OsStr;
use std::fmt;

/// Why a mask string could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaskError {
    /// The mask contains no patterns at all.
    Empty,
    /// A `[` class is never closed with `]`.
    UnclosedClass,
    /// A `"` quote is never closed.
    UnclosedQuote,
    /// More than one top-level `|` exclusion separator.
    MultipleExclusions,
}

impl fmt::Display for MaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MaskError::Empty => "mask is empty",
            MaskError::UnclosedClass => "unclosed '[' in mask",
            MaskError::UnclosedQuote => "unclosed '\"' in mask",
            MaskError::MultipleExclusions => "more than one '|' in mask",
        })
    }
}

impl std::error::Error for MaskError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Literal(char),
    AnyChar,
    Star,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

type Pattern = Vec<Token>;

/// A parsed, reusable mask list. See the module docs for the syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    source: String,
    include: Vec<Pattern>,
    exclude: Vec<Pattern>,
    case_sensitive: bool,
}

impl Mask {
    /// Parses a case-insensitive mask list.
    pub fn new(pattern: &str) -> Result<Mask, MaskError> {
        Self::build(pattern, false)
    }

    /// Parses a mask list that compares characters exactly.
    pub fn case_sensitive(pattern: &str) -> Result<Mask, MaskError> {
        Self::build(pattern, true)
    }

    fn build(source: &str, case_sensitive: bool) -> Result<Mask, MaskError> {
        let (include, exclude) = parse(source, case_sensitive)?;
        let include = if include.is_empty() {
            if exclude.is_empty() {
                return Err(MaskError::Empty);
            }
            vec![vec![Token::Star]]
        } else {
            include
        };
        Ok(Mask {
            source: source.to_owned(),
            include,
            exclude,
            case_sensitive,
        })
    }

    /// The mask text this was parsed from.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Whether `name` (a bare file name, not a path) matches. Non-UTF-8
    /// names are compared through their lossy UTF-8 form.
    pub fn matches(&self, name: &OsStr) -> bool {
        let name = name.to_string_lossy();
        let cs = self.case_sensitive;
        self.include.iter().any(|p| match_pattern(p, &name, cs))
            && !self.exclude.iter().any(|p| match_pattern(p, &name, cs))
    }
}

impl fmt::Display for Mask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn unfold_upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// Single-pass parser producing (include, exclude) pattern lists.
fn parse(src: &str, case_sensitive: bool) -> Result<(Vec<Pattern>, Vec<Pattern>), MaskError> {
    let chars: Vec<char> = src.chars().collect();
    let mut include = Vec::new();
    let mut exclude = Vec::new();
    let mut in_exclude = false;
    let mut quoted = false;
    let mut cur: Pattern = Vec::new();
    // Unquoted whitespace is held back so it can be dropped when it turns
    // out to be leading or trailing.
    let mut pending_ws: Vec<char> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        let token = match c {
            '"' => {
                quoted = !quoted;
                continue;
            }
            ',' | ';' | '|' if !quoted => {
                pending_ws.clear();
                let list = if in_exclude {
                    &mut exclude
                } else {
                    &mut include
                };
                if !cur.is_empty() {
                    list.push(std::mem::take(&mut cur));
                }
                if c == '|' {
                    if in_exclude {
                        return Err(MaskError::MultipleExclusions);
                    }
                    in_exclude = true;
                }
                continue;
            }
            c if c.is_whitespace() && !quoted => {
                pending_ws.push(c);
                continue;
            }
            '*' => Token::Star,
            '?' => Token::AnyChar,
            '[' => {
                let (token, next) = parse_class(&chars, i)?;
                i = next;
                token
            }
            c if case_sensitive => Token::Literal(c),
            c => Token::Literal(fold(c)),
        };
        if !cur.is_empty() {
            cur.extend(pending_ws.iter().map(|&w| Token::Literal(w)));
        }
        pending_ws.clear();
        if token == Token::Star && cur.last() == Some(&Token::Star) {
            continue;
        }
        cur.push(token);
    }
    if quoted {
        return Err(MaskError::UnclosedQuote);
    }
    if !cur.is_empty() {
        if in_exclude {
            exclude.push(cur);
        } else {
            include.push(cur);
        }
    }
    Ok((include, exclude))
}

/// Parses a class whose `[` was just consumed; `i` indexes the character
/// after it. Returns the token and the index after the closing `]`.
fn parse_class(chars: &[char], mut i: usize) -> Result<(Token, usize), MaskError> {
    let negated = matches!(chars.get(i), Some('!' | '^'));
    if negated {
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    loop {
        let c = *chars.get(i).ok_or(MaskError::UnclosedClass)?;
        i += 1;
        match c {
            ']' if !first => break,
            ',' => {}
            lo => {
                let range_end = chars.get(i + 1).copied().filter(|&hi| hi != ']');
                match (chars.get(i), range_end) {
                    (Some('-'), Some(hi)) => {
                        i += 2;
                        ranges.push(if lo <= hi { (lo, hi) } else { (hi, lo) });
                    }
                    _ => ranges.push((lo, lo)),
                }
            }
        }
        first = false;
    }
    Ok((Token::Class { negated, ranges }, i))
}

fn token_matches(token: &Token, c: char, case_sensitive: bool) -> bool {
    match token {
        Token::Literal(l) => {
            if case_sensitive {
                *l == c
            } else {
                *l == fold(c)
            }
        }
        Token::AnyChar => true,
        Token::Star => false,
        Token::Class { negated, ranges } => {
            let within = |x: char| ranges.iter().any(|&(lo, hi)| lo <= x && x <= hi);
            let hit =
                within(c) || (!case_sensitive && (within(fold(c)) || within(unfold_upper(c))));
            hit != *negated
        }
    }
}

/// Two-pointer wildcard match. On a mismatch after a `*`, the star is
/// made to swallow one more character and matching resumes right after
/// it; only the most recent star is ever revisited, which is sufficient
/// because a later star can absorb anything an earlier one could.
fn match_pattern(pattern: &[Token], name: &str, case_sensitive: bool) -> bool {
    let mut p = 0;
    let mut n = 0;
    // (pattern index after the star, name byte index the star resumes at)
    let mut backtrack: Option<(usize, usize)> = None;
    while let Some(c) = name[n..].chars().next() {
        match pattern.get(p) {
            Some(Token::Star) => {
                p += 1;
                backtrack = Some((p, n));
                continue;
            }
            Some(token) if token_matches(token, c, case_sensitive) => {
                p += 1;
                n += c.len_utf8();
                continue;
            }
            _ => {}
        }
        match backtrack {
            Some((bp, bn)) => {
                let skipped = name[bn..].chars().next().map_or(1, char::len_utf8);
                backtrack = Some((bp, bn + skipped));
                p = bp;
                n = bn + skipped;
            }
            None => return false,
        }
    }
    pattern[p..].iter().all(|t| *t == Token::Star)
}
