//! Far-style mask lists: wildcards, classes, lists, exclusions, case
//! rules, error reporting, and a matcher that stays linear-ish on
//! adversarial patterns.

use farm_core::glob::{Mask, MaskError};
use proptest::prelude::*;
use std::ffi::OsStr;
use std::time::{Duration, Instant};

fn hit(mask: &str, name: &str) -> bool {
    Mask::new(mask).unwrap().matches(OsStr::new(name))
}

#[test]
fn star_and_question_mark() {
    assert!(hit("*.rs", "main.rs"));
    assert!(!hit("*.rs", "main.rsx"));
    assert!(hit("?.c", "a.c"));
    assert!(!hit("?.c", "ab.c"));
    assert!(hit("a*b*c", "a-x-b-y-c"));
    assert!(!hit("a*b*c", "a-x-c-y-b"));
    assert!(hit("*", "Makefile"));
}

#[test]
fn no_implicit_extension_magic() {
    assert!(!hit("*.*", "Makefile"), "*.* requires a dot");
    assert!(hit("*.*", "a.b"));
    assert!(
        !hit("*.", "Makefile"),
        "'*.' is literal, not 'no extension'"
    );
    assert!(hit("*.", "trailing."));
}

#[test]
fn case_insensitive_by_default_and_exact_on_request() {
    assert!(hit("*.RS", "Main.rs"));
    assert!(hit("ÄPFEL*", "äpfel.txt"));
    let exact = Mask::case_sensitive("*.RS").unwrap();
    assert!(!exact.matches(OsStr::new("main.rs")));
    assert!(exact.matches(OsStr::new("MAIN.RS")));
}

#[test]
fn comma_and_semicolon_separated_lists_with_spaces() {
    assert!(hit("*.rs,*.toml", "Cargo.toml"));
    assert!(hit("*.rs;*.toml", "lib.rs"));
    assert!(!hit("*.rs,*.toml", "README.md"));
    assert!(hit(" *.rs , *.md ", "a.md"));
    assert!(
        hit(" a.md ", "a.md"),
        "surrounding spaces are not part of a pattern"
    );
    assert!(!hit(" a.md ", " a.md"));
    assert!(hit("my file", "my file"), "inner spaces are kept");
}

#[test]
fn exclusion_after_pipe() {
    let mask = "*.rs,*.toml|target*";
    assert!(hit(mask, "lib.rs"));
    assert!(hit(mask, "Cargo.toml"));
    assert!(!hit(mask, "target.rs"), "excluded even though included");
    assert!(!hit(mask, "README.md"));
    assert!(
        hit("|*.bak", "notes.txt"),
        "empty include part means everything"
    );
    assert!(!hit("|*.bak", "notes.bak"));
}

#[test]
fn character_classes() {
    assert!(hit("[a-c]*", "apple"));
    assert!(hit("[a-c]*", "Cherry"), "classes follow the case rule too");
    assert!(!hit("[a-c]*", "dog"));
    assert!(hit("[!a-c]*", "dog"));
    assert!(!hit("[!a-c]*", "apple"));
    assert!(hit("file[0-9].txt", "file7.txt"));
    assert!(!hit("file[0-9].txt", "fileX.txt"));
    assert!(
        hit("[c,x-z].txt", "c.txt"),
        "Far-style comma list inside a class"
    );
    assert!(hit("[c,x-z].txt", "y.txt"));
    assert!(!hit("[c,x-z].txt", "d.txt"));
    assert!(hit("[]]", "]"), "']' first in a class is literal");
    assert!(hit("[a-]", "-"));
}

#[test]
fn quoted_patterns_keep_separators_and_spaces() {
    assert!(hit("\"a,b.txt\"", "a,b.txt"));
    assert!(!hit("\"a,b.txt\"", "a"));
    assert!(hit("\"my file*\",*.md", "my file.txt"));
}

#[test]
fn parse_errors() {
    assert_eq!(Mask::new(""), Err(MaskError::Empty));
    assert_eq!(Mask::new("   "), Err(MaskError::Empty));
    assert_eq!(Mask::new(",;"), Err(MaskError::Empty));
    assert_eq!(Mask::new("[a-"), Err(MaskError::UnclosedClass));
    assert_eq!(Mask::new("\"abc"), Err(MaskError::UnclosedQuote));
    assert_eq!(Mask::new("a|b|c"), Err(MaskError::MultipleExclusions));
}

#[test]
fn keeps_its_source_text() {
    let mask = Mask::new("*.rs|target*").unwrap();
    assert_eq!(mask.as_str(), "*.rs|target*");
    assert_eq!(mask.to_string(), "*.rs|target*");
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_names_match_through_their_lossy_form() {
    use std::os::unix::ffi::OsStrExt;
    let name = OsStr::from_bytes(b"bad\xffname.txt");
    assert!(Mask::new("*.txt").unwrap().matches(name));
    assert!(Mask::new("bad*name.txt").unwrap().matches(name));
    assert!(Mask::new("bad?name.txt").unwrap().matches(name));
}

#[test]
fn adversarial_pattern_is_fast() {
    let pattern = format!("{}b", "*a".repeat(30));
    let mask = Mask::new(&pattern).unwrap();
    let name = "a".repeat(20_000);
    let started = Instant::now();
    assert!(!mask.matches(OsStr::new(&name)));
    assert!(mask.matches(OsStr::new(&format!("{name}b"))));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "took {:?}",
        started.elapsed()
    );
}

#[derive(Debug, Clone, Copy)]
enum Tok {
    Lit(char),
    Any,
    Star,
    Class { negated: bool, member: char },
}

fn tok_text(t: Tok) -> String {
    match t {
        Tok::Lit(c) => c.to_string(),
        Tok::Any => "?".into(),
        Tok::Star => "*".into(),
        Tok::Class { negated, member } => format!("[{}{member}]", if negated { "!" } else { "" }),
    }
}

/// Straightforward recursive reference matcher (exponential, fine for
/// the short inputs generated here).
fn reference(pat: &[Tok], name: &[char]) -> bool {
    match pat.split_first() {
        None => name.is_empty(),
        Some((Tok::Star, rest)) => (0..=name.len()).any(|i| reference(rest, &name[i..])),
        Some((t, rest)) => match name.split_first() {
            None => false,
            Some((&c, tail)) => {
                let ok = match *t {
                    Tok::Lit(l) => l == c,
                    Tok::Any => true,
                    Tok::Class { negated, member } => (member == c) != negated,
                    Tok::Star => unreachable!(),
                };
                ok && reference(rest, tail)
            }
        },
    }
}

fn tok_strategy() -> impl Strategy<Value = Tok> {
    prop_oneof![
        3 => prop_oneof![Just('a'), Just('b')].prop_map(Tok::Lit),
        1 => Just(Tok::Any),
        2 => Just(Tok::Star),
        1 => (any::<bool>(), prop_oneof![Just('a'), Just('b')])
            .prop_map(|(negated, member)| Tok::Class { negated, member }),
    ]
}

proptest! {
    #[test]
    fn agrees_with_reference_case_sensitive(
        pat in prop::collection::vec(tok_strategy(), 1..8),
        name in "[ab]{0,12}",
    ) {
        let text: String = pat.iter().map(|&t| tok_text(t)).collect();
        let mask = Mask::case_sensitive(&text).unwrap();
        let chars: Vec<char> = name.chars().collect();
        prop_assert_eq!(mask.matches(OsStr::new(&name)), reference(&pat, &chars), "mask {}", text);
    }

    #[test]
    fn agrees_with_lowercased_reference_case_insensitive(
        pat in prop::collection::vec(tok_strategy(), 1..8),
        name in "[abAB]{0,12}",
    ) {
        let text: String = pat.iter().map(|&t| tok_text(t)).collect();
        let mask = Mask::new(&text.to_uppercase()).unwrap();
        let lowered: Vec<char> = name.to_lowercase().chars().collect();
        prop_assert_eq!(mask.matches(OsStr::new(&name)), reference(&pat, &lowered), "mask {}", text);
    }
}
