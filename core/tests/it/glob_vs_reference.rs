//! The mask matcher against an independent recursive reference, on random
//! patterns and names including non-ASCII case pairs, plus pathological
//! inputs that would blow up a naive backtracking matcher.

use farm_core::glob::Mask;
use proptest::prelude::*;
use std::ffi::OsStr;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
enum Tok {
    Lit(char),
    Any,
    Star,
    Class(bool, Vec<(char, char)>),
}

fn alphabet() -> impl Strategy<Value = char> {
    prop_oneof![
        Just('a'),
        Just('b'),
        Just('A'),
        Just('B'),
        Just('.'),
        Just('é'),
        Just('É'),
        Just('ß'),
        Just('Σ'),
        Just('σ'),
        Just('ς'),
        Just('1'),
    ]
}

fn tok() -> impl Strategy<Value = Tok> {
    prop_oneof![
        4 => alphabet().prop_map(Tok::Lit),
        1 => Just(Tok::Any),
        2 => Just(Tok::Star),
        1 => (any::<bool>(), proptest::collection::vec((alphabet(), alphabet()), 1..3))
            .prop_map(|(neg, r)| Tok::Class(neg, r)),
    ]
}

fn render(p: &[Tok]) -> String {
    let mut s = String::new();
    for t in p {
        match t {
            Tok::Lit(c) => s.push(*c),
            Tok::Any => s.push('?'),
            Tok::Star => s.push('*'),
            Tok::Class(neg, ranges) => {
                s.push('[');
                if *neg {
                    s.push('!');
                }
                for (i, (a, b)) in ranges.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    s.push(*a);
                    if a != b {
                        s.push('-');
                        s.push(*b);
                    }
                }
                s.push(']');
            }
        }
    }
    s
}

fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn upper(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn tok_matches(t: &Tok, c: char, cs: bool) -> bool {
    match t {
        Tok::Lit(l) => {
            if cs {
                *l == c
            } else {
                lower(*l) == lower(c)
            }
        }
        Tok::Any => true,
        Tok::Star => unreachable!(),
        Tok::Class(neg, ranges) => {
            let within = |x: char| ranges.iter().any(|&(a, b)| a.min(b) <= x && x <= a.max(b));
            let hit = within(c) || (!cs && (within(lower(c)) || within(upper(c))));
            hit != *neg
        }
    }
}

/// Exhaustive memoized reference matcher.
fn reference(p: &[Tok], n: &[char], cs: bool) -> bool {
    let mut memo = vec![vec![None; n.len() + 1]; p.len() + 1];
    fn go(
        p: &[Tok],
        n: &[char],
        i: usize,
        j: usize,
        cs: bool,
        memo: &mut Vec<Vec<Option<bool>>>,
    ) -> bool {
        if let Some(r) = memo[i][j] {
            return r;
        }
        let r = if i == p.len() {
            j == n.len()
        } else {
            match &p[i] {
                Tok::Star => (j..=n.len()).any(|k| go(p, n, i + 1, k, cs, memo)),
                t => j < n.len() && tok_matches(t, n[j], cs) && go(p, n, i + 1, j + 1, cs, memo),
            }
        };
        memo[i][j] = Some(r);
        r
    }
    go(p, n, 0, 0, cs, &mut memo)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn single_pattern_matches_like_the_reference(
        pattern in proptest::collection::vec(tok(), 1..7),
        name in proptest::collection::vec(alphabet(), 0..9),
        cs in any::<bool>(),
    ) {
        let text = render(&pattern);
        let mask = if cs { Mask::case_sensitive(&text) } else { Mask::new(&text) };
        let mask = mask.unwrap();
        let name_s: String = name.iter().collect();
        prop_assert_eq!(
            mask.matches(OsStr::new(&name_s)),
            reference(&pattern, &name, cs),
            "mask {:?} name {:?} cs {}", text, name_s, cs
        );
    }

    #[test]
    fn lists_and_exclusions_combine_like_the_reference(
        inc in proptest::collection::vec(proptest::collection::vec(tok(), 1..5), 0..3),
        exc in proptest::collection::vec(proptest::collection::vec(tok(), 1..5), 0..3),
        name in proptest::collection::vec(alphabet(), 0..7),
    ) {
        prop_assume!(!(inc.is_empty() && exc.is_empty()));
        let join = |ps: &[Vec<Tok>]| ps.iter().map(|p| render(p)).collect::<Vec<_>>().join(";");
        let text = if exc.is_empty() { join(&inc) } else { format!("{}|{}", join(&inc), join(&exc)) };
        let mask = Mask::new(&text).unwrap();
        let name_s: String = name.iter().collect();
        let included = inc.is_empty() || inc.iter().any(|p| reference(p, &name, false));
        let excluded = exc.iter().any(|p| reference(p, &name, false));
        prop_assert_eq!(mask.matches(OsStr::new(&name_s)), included && !excluded, "mask {:?} name {:?}", text, name_s);
    }

    #[test]
    fn arbitrary_mask_text_never_panics(text in "\\PC{0,20}", name in "\\PC{0,20}") {
        if let Ok(mask) = Mask::new(&text) {
            let _ = mask.matches(OsStr::new(&name));
        }
        if let Ok(mask) = Mask::case_sensitive(&text) {
            let _ = mask.matches(OsStr::new(&name));
        }
    }
}

#[test]
fn pathological_patterns_stay_fast() {
    let name = "a".repeat(20_000);
    let started = Instant::now();
    for pattern in [
        "*a*a*a*a*a*a*a*a*a*b",
        "*?*?*?*?*?*?*?*?*?*?*b",
        "a*a*a*a*a*a*a*a*[b]",
        "*[a-a]*[a-a]*[a-a]*[!a]",
    ] {
        assert!(
            !Mask::new(pattern).unwrap().matches(OsStr::new(&name)),
            "{pattern}"
        );
    }
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_names_match_through_replacement_characters() {
    use std::os::unix::ffi::OsStrExt;
    let name = OsStr::from_bytes(&[b'a', 0xFF, b'.', b't', b'x', b't']);
    assert!(Mask::new("*.txt").unwrap().matches(name));
    assert!(Mask::new("a?.TXT").unwrap().matches(name));
    assert!(!Mask::new("a.txt").unwrap().matches(name));
}
