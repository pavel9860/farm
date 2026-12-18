//! Name generation for the multi-rename tool: template expansion, search
//! and replace, and case change.

use super::{CaseChange, Date, RenameRule};
use regex::{NoExpand, Regex, RegexBuilder};

/// One piece of a parsed template.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Literal(String),
    /// `[N]`, `[N3]`, `[N2-5]`, `[N2-]`: characters of the name without
    /// extension, 1-based and inclusive.
    Name {
        from: usize,
        to: Option<usize>,
    },
    Ext,
    Counter {
        width: usize,
    },
    Year,
    Month,
    Day,
    Parent,
}

/// Widest zero padding `[C:n]` accepts.
const MAX_COUNTER_WIDTH: usize = 20;

fn parse_token(body: &str) -> Option<Token> {
    match body {
        "N" => return Some(Token::Name { from: 1, to: None }),
        "E" => return Some(Token::Ext),
        "C" => return Some(Token::Counter { width: 0 }),
        "Y" => return Some(Token::Year),
        "M" => return Some(Token::Month),
        "D" => return Some(Token::Day),
        "P" => return Some(Token::Parent),
        _ => {}
    }
    if let Some(width) = body.strip_prefix("C:") {
        let width: usize = width.parse().ok()?;
        return Some(Token::Counter {
            width: width.min(MAX_COUNTER_WIDTH),
        });
    }
    let range = body.strip_prefix('N')?;
    let (from, to) = match range.split_once('-') {
        None => {
            let n: usize = range.parse().ok()?;
            (n, Some(n))
        }
        Some((a, "")) => (a.parse().ok()?, None),
        Some((a, b)) => (a.parse().ok()?, Some(b.parse().ok()?)),
    };
    (from >= 1 && to.is_none_or(|t| t >= from)).then_some(Token::Name { from, to })
}

/// A template split into tokens. Bracketed text that is not a known
/// placeholder, and an unclosed `[`, stay literal.
fn parse(template: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut literal = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('[') {
        literal.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(']') {
            Some(close) => match parse_token(&after[..close]) {
                Some(token) => {
                    if !literal.is_empty() {
                        tokens.push(Token::Literal(std::mem::take(&mut literal)));
                    }
                    tokens.push(token);
                    rest = &after[close + 1..];
                }
                None => {
                    literal.push('[');
                    rest = after;
                }
            },
            None => {
                literal.push('[');
                rest = after;
            }
        }
    }
    literal.push_str(rest);
    if !literal.is_empty() {
        tokens.push(Token::Literal(literal));
    }
    tokens
}

/// Splits a file name into stem and extension the way panels do: the
/// extension follows the last dot and needs a non-empty stem before it,
/// so `.bashrc` and `archive.` have none. Directories have none either.
pub(super) fn split_name(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, ext),
        _ => (name, ""),
    }
}

/// What a template is expanded for.
pub(super) struct Subject<'a> {
    pub name: &'a str,
    pub is_dir: bool,
    pub parent: &'a str,
    pub date: Option<Date>,
    pub counter: u64,
}

fn expand(tokens: &[Token], s: &Subject<'_>) -> String {
    let (stem, ext) = split_name(s.name, s.is_dir);
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Literal(text) => out.push_str(text),
            Token::Name { from, to } => {
                let skip = from - 1;
                match to {
                    Some(to) => out.extend(stem.chars().skip(skip).take(to - skip)),
                    None => out.extend(stem.chars().skip(skip)),
                }
            }
            Token::Ext if ext.is_empty() => {
                // "[N].[E]" must leave an extensionless name as it was.
                if out.ends_with('.') {
                    out.pop();
                }
            }
            Token::Ext => out.push_str(ext),
            Token::Counter { width } => out.push_str(&format!("{:0width$}", s.counter)),
            Token::Year => {
                if let Some(d) = s.date {
                    out.push_str(&format!("{:04}", d.year));
                }
            }
            Token::Month => {
                if let Some(d) = s.date {
                    out.push_str(&format!("{:02}", d.month));
                }
            }
            Token::Day => {
                if let Some(d) = s.date {
                    out.push_str(&format!("{:02}", d.day));
                }
            }
            Token::Parent => out.push_str(s.parent),
        }
    }
    out
}

fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_word_start = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if at_word_start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            at_word_start = false;
        } else {
            out.push(c);
            at_word_start = true;
        }
    }
    out
}

/// A [`RenameRule`] prepared for applying to many names.
pub(super) struct Transform {
    tokens: Vec<Token>,
    replace: Option<(Regex, String, bool)>,
    case: CaseChange,
    counter_start: u64,
    counter_step: u64,
}

impl Transform {
    /// Compiles `rule`; fails with the regex error message when the search
    /// pattern is not a valid regular expression.
    pub fn new(rule: &RenameRule) -> Result<Transform, String> {
        let replace = if rule.search.is_empty() {
            None
        } else {
            let pattern = if rule.regex {
                rule.search.clone()
            } else {
                regex::escape(&rule.search)
            };
            let re = RegexBuilder::new(&pattern)
                .case_insensitive(!rule.case_sensitive)
                .build()
                .map_err(|e| e.to_string())?;
            Some((re, rule.replace.clone(), rule.regex))
        };
        Ok(Transform {
            tokens: parse(&rule.template),
            replace,
            case: rule.case,
            counter_start: rule.counter_start,
            counter_step: rule.counter_step,
        })
    }

    /// The counter value of the `index`-th item.
    pub fn counter(&self, index: usize) -> u64 {
        let index = u64::try_from(index).unwrap_or(u64::MAX);
        self.counter_start
            .saturating_add(index.saturating_mul(self.counter_step))
    }

    /// The new name: template, then search and replace, then case change.
    pub fn apply(&self, subject: &Subject<'_>) -> String {
        let mut name = expand(&self.tokens, subject);
        if let Some((re, replacement, expand_captures)) = &self.replace {
            name = if *expand_captures {
                re.replace_all(&name, replacement.as_str()).into_owned()
            } else {
                re.replace_all(&name, NoExpand(replacement)).into_owned()
            };
        }
        match self.case {
            CaseChange::Keep => name,
            CaseChange::Lower => name.to_lowercase(),
            CaseChange::Upper => name.to_uppercase(),
            CaseChange::Title => title_case(&name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_unclosed_brackets_stay_literal() {
        assert_eq!(parse("a[X]b[N"), vec![Token::Literal("a[X]b[N".into())]);
        assert_eq!(parse("[N0-2]"), vec![Token::Literal("[N0-2]".into())]);
        assert_eq!(parse("[N5-2]"), vec![Token::Literal("[N5-2]".into())]);
    }

    #[test]
    fn title_case_capitalises_each_word() {
        assert_eq!(
            title_case("hello wORLD-foo_bar 2x"),
            "Hello World-Foo_Bar 2x"
        );
    }
}
