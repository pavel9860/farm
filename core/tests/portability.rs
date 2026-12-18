//! Source-level checks for mistakes that only show on other systems. CI
//! caught each of these on macOS or Windows; this finds them on Linux.

use std::fs;
use std::path::{Path, PathBuf};

fn test_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    for dir in ["core/tests", "tui/tests", "testkit/src"] {
        let mut stack = vec![root.join(dir)];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn has_high_byte_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(3)).any(|i| {
        bytes[i] == b'\\'
            && bytes[i + 1] == b'x'
            && bytes[i + 2].is_ascii_hexdigit()
            && matches!(bytes[i + 2], b'8'..=b'9' | b'a'..=b'f' | b'A'..=b'F')
    }) || text.contains("0xFF")
        || text.contains("0xff")
        || text.contains("0x80")
}

/// Windows has no `std::os::unix`: a test file using it must be gated, or
/// its imports and helpers are unused (and `-D warnings` fails) there.
#[test]
fn files_using_unix_apis_are_gated_to_unix() {
    let mut bad = Vec::new();
    for f in test_files() {
        let text = fs::read_to_string(&f).unwrap();
        let uses =
            text.contains("os::unix") || text.contains("OsStrExt") || text.contains("OsStringExt");
        let gated = text.contains("cfg(unix)")
            || text.contains("cfg(all(unix")
            || text.contains("cfg(not(windows))");
        if uses && !gated {
            bad.push(f.display().to_string());
        }
    }
    assert!(
        bad.is_empty(),
        "Unix-only code without a cfg gate: {bad:#?}"
    );
}

/// APFS refuses non-UTF-8 file names: a test that creates one must opt out
/// on macOS (an `ignore`, or a `not(target_os = "macos")` gate).
#[test]
fn tests_creating_non_utf8_names_opt_out_on_macos() {
    let mut bad = Vec::new();
    for f in test_files() {
        let text = fs::read_to_string(&f).unwrap();
        if !text.contains("from_bytes") && !text.contains("from_vec") {
            continue;
        }
        if text.contains("not(target_os = \"macos\")")
            && !text.contains("#[test]\n#[cfg_attr(target_os")
        {
            continue;
        }
        let mut parts = text.split("#[test]");
        parts.next();
        for chunk in parts {
            let end = chunk.find("\n}\n").unwrap_or(chunk.len());
            let (body, _) = chunk.split_at(end);
            let header: String = body.lines().take(4).collect::<Vec<_>>().join("\n");
            let makes_name = (body.contains("from_bytes") || body.contains("from_vec"))
                && has_high_byte_literal(body)
                && (body.contains("join(") || body.contains("create") || body.contains("write("));
            if makes_name && !header.contains("macos") {
                let name = body
                    .lines()
                    .find(|l| l.contains("fn "))
                    .unwrap_or("?")
                    .trim();
                bad.push(format!("{}: {name}", f.display()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "no macOS opt-out for non-UTF-8 names: {bad:#?}"
    );
}

/// macOS limits a path to 1024 bytes; deep-tree tests must not build more.
#[test]
fn deep_tree_tests_stay_under_the_macos_path_limit() {
    for f in test_files() {
        let text = fs::read_to_string(&f).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let count = line
                .trim()
                .strip_prefix("for _ in 0..")
                .and_then(|r| r.split(' ').next())
                .and_then(|n| n.parse::<usize>().ok());
            let pushes = lines.get(i + 1).is_some_and(|l| l.contains(".push("));
            assert!(
                !(count.is_some_and(|n| n >= 500) && pushes),
                "{}:{}: path built from 500+ components exceeds macOS PATH_MAX",
                f.display(),
                i + 1
            );
        }
    }
}
