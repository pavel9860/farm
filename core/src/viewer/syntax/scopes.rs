//! The embedded grammar set, syntax detection and the mapping from
//! TextMate scopes onto [`SyntaxRole`]s.

use super::SyntaxRole;
use std::collections::HashMap;
use std::sync::OnceLock;
use syntect::parsing::{Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// The grammars bundled with syntect (about 75 languages), loaded on
/// first use. Loading takes tens of milliseconds, so only worker threads
/// call this.
pub(crate) fn syntax_set() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// The grammar for a file called `name` whose first line is `first_line`:
/// by extension, then by whole name (`Makefile`), then by the first line
/// (`#!/bin/sh`, `<?xml`). Plain text counts as none.
pub(crate) fn detect<'s>(
    set: &'s SyntaxSet,
    name: &str,
    first_line: &str,
) -> Option<&'s SyntaxReference> {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty());
    let found = ext
        .and_then(|e| {
            set.find_syntax_by_extension(e)
                .or_else(|| set.find_syntax_by_extension(&e.to_ascii_lowercase()))
        })
        .or_else(|| set.find_syntax_by_extension(name))
        .or_else(|| set.find_syntax_by_first_line(first_line));
    found.filter(|s| s.name != set.find_syntax_plain_text().name)
}

/// The role of a single scope name, by its dotted prefix; more specific
/// prefixes first.
pub fn role_for_scope(scope: &str) -> Option<SyntaxRole> {
    const TABLE: &[(&str, SyntaxRole)] = &[
        ("comment", SyntaxRole::Comment),
        ("constant.character.escape", SyntaxRole::Escape),
        ("constant.numeric", SyntaxRole::Number),
        ("constant", SyntaxRole::Constant),
        ("support.constant", SyntaxRole::Constant),
        ("variable.language", SyntaxRole::Constant),
        ("string", SyntaxRole::String),
        ("markup.raw", SyntaxRole::String),
        ("keyword.operator", SyntaxRole::Operator),
        ("keyword", SyntaxRole::Keyword),
        ("storage.type", SyntaxRole::Keyword),
        ("storage.modifier", SyntaxRole::Keyword),
        ("storage", SyntaxRole::Keyword),
        ("entity.name.function", SyntaxRole::Function),
        ("support.function", SyntaxRole::Function),
        ("variable.function", SyntaxRole::Function),
        ("meta.function-call", SyntaxRole::Function),
        ("entity.name.tag", SyntaxRole::Tag),
        ("entity.other.attribute-name", SyntaxRole::Attribute),
        ("entity.name.section", SyntaxRole::Heading),
        ("markup.heading", SyntaxRole::Heading),
        ("entity.name", SyntaxRole::Type),
        ("entity.other.inherited-class", SyntaxRole::Type),
        ("support.type", SyntaxRole::Type),
        ("support.class", SyntaxRole::Type),
        ("markup.inserted", SyntaxRole::Inserted),
        ("markup.deleted", SyntaxRole::Deleted),
        ("invalid", SyntaxRole::Invalid),
        ("punctuation", SyntaxRole::Punctuation),
    ];
    TABLE
        .iter()
        .find(|(prefix, _)| {
            scope == *prefix
                || scope
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
        .map(|&(_, role)| role)
}

/// Caches [`role_for_scope`] per interned scope.
#[derive(Default)]
pub(super) struct RoleCache {
    roles: HashMap<Scope, Option<SyntaxRole>>,
}

impl RoleCache {
    fn role(&mut self, scope: Scope) -> Option<SyntaxRole> {
        *self
            .roles
            .entry(scope)
            .or_insert_with(|| role_for_scope(&scope.build_string()))
    }

    /// The role of the innermost scope of `stack` that has one.
    /// Punctuation only counts when nothing encloses it (the quotes of a
    /// string take the string's role).
    pub(super) fn stack_role(&mut self, stack: &ScopeStack) -> Option<SyntaxRole> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_prefixes() {
        assert_eq!(
            role_for_scope("comment.line.double-slash.rust"),
            Some(SyntaxRole::Comment)
        );
        assert_eq!(
            role_for_scope("constant.numeric.integer"),
            Some(SyntaxRole::Number)
        );
        assert_eq!(
            role_for_scope("constant.character.escape.c"),
            Some(SyntaxRole::Escape)
        );
        assert_eq!(
            role_for_scope("keyword.operator.arithmetic"),
            Some(SyntaxRole::Operator)
        );
        assert_eq!(role_for_scope("keyword.control"), Some(SyntaxRole::Keyword));
        assert_eq!(
            role_for_scope("entity.name.function.rust"),
            Some(SyntaxRole::Function)
        );
        assert_eq!(
            role_for_scope("entity.name.struct.rust"),
            Some(SyntaxRole::Type)
        );
        assert_eq!(role_for_scope("source.rust"), None);
        assert_eq!(role_for_scope("meta.block"), None);
        assert_eq!(role_for_scope("stringly"), None);
    }
}
