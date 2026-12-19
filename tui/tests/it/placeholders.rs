//! Adversarial tests for user-menu placeholders: hostile file names must
//! reach the command as exactly one argument naming that file, under
//! POSIX shells and under fish, which treats backslashes inside single
//! quotes differently.
#![cfg(unix)]

use farm_tui::placeholders::{CommandContext, expand};
use farm_tui::shell::quote;
use std::path::{Path, PathBuf};
use std::process::Command;

const NASTY: &[&str] = &[
    "plain",
    "it's",
    "a b",
    "$(touch pwned)",
    "`touch pwned`",
    "back\\slash",
    "ends\\",
    "x\\'; touch pwned; echo '",
    "new\nline",
    "=ls",
    "%1",
    "~",
    "-n",
    "--help",
    "*",
    "semi;colon",
    "\"dq\"",
];

/// Splits `line` into words the way fish does for the subset of syntax
/// [`quote`] produces: single quotes (in which `\\` and `\'` are escapes)
/// and backslash escapes outside quotes.
fn fish_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '\'' => break,
                        '\\' if matches!(chars.peek(), Some('\\' | '\'')) => {
                            word.push(chars.next().unwrap());
                        }
                        q => word.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    word.push(n);
                }
            }
            ' ' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                assert!(
                    c.is_alphanumeric() || "._-/+@:,".contains(c),
                    "unquoted {c:?} in {line:?}"
                );
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

#[test]
fn quoted_names_read_back_unchanged_in_fish() {
    for name in NASTY {
        assert_eq!(fish_words(&quote(name)), [*name], "quote({name:?})");
    }
}

#[test]
fn quoted_names_read_back_unchanged_in_sh() {
    let tmp = tempfile::tempdir().unwrap();
    for name in NASTY {
        let line = format!("printf '%s\\0' {}", quote(name));
        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg(&line)
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert_eq!(out.stdout, format!("{name}\0").as_bytes(), "{line:?}");
    }
    assert!(!tmp.path().join("pwned").exists());
}

#[test]
fn a_name_starting_with_a_dash_is_not_taken_for_an_option() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["-n", "-n x"] {
        let file = tmp.path().join(name);
        std::fs::write(&file, "hello\n").unwrap();
        let targets: Vec<PathBuf> = vec![file.clone()];
        let ctx = CommandContext {
            cursor: Some(&file),
            targets: &targets,
            dir: tmp.path(),
            other: Path::new("/"),
        };
        for template in ["cat {name}", "cat {stem}"] {
            let line = expand(template, &ctx).unwrap();
            let out = Command::new("/bin/sh")
                .arg("-c")
                .arg(&line)
                .current_dir(tmp.path())
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert_eq!(out.stdout, b"hello\n", "{template} -> {line:?}");
        }
    }
}
