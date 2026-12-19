//! Applying a unified diff to the old text must give the new text.

use farm_core::diff::unified;
use proptest::prelude::*;

/// Applies the hunks of `diff` to `old`.
fn apply(old: &str, diff: &str) -> String {
    let src: Vec<&str> = old.split_inclusive('\n').collect();
    let mut out = String::new();
    let mut at = 0;
    let mut lines = diff.lines().skip(2).peekable();
    while let Some(head) = lines.next() {
        let spec = head
            .strip_prefix("@@ -")
            .unwrap()
            .split(' ')
            .next()
            .unwrap();
        let (start, len) = spec.split_once(',').unwrap();
        let start: usize = start.parse().unwrap();
        let len: usize = len.parse().unwrap();
        let first = if len == 0 { start } else { start - 1 };
        while at < first {
            out += src[at];
            at += 1;
        }
        while let Some(next) = lines.peek() {
            if next.starts_with("@@") {
                break;
            }
            let line = lines.next().unwrap();
            match line.as_bytes()[0] {
                b' ' => {
                    out += src[at];
                    at += 1;
                }
                b'-' => at += 1,
                b'+' => {
                    out += &line[1..];
                    out.push('\n');
                }
                _ => {}
            }
        }
    }
    while at < src.len() {
        out += src[at];
        at += 1;
    }
    out
}

fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(0u8..6, 0..40)
        .prop_map(|v| v.iter().map(|n| format!("line{n}\n")).collect::<String>())
}

proptest! {
    #[test]
    fn the_diff_turns_old_into_new(old in text(), new in text(), context in 0usize..4) {
        let diff = unified(&old, &new, "a", "b", context).unwrap();
        if old == new {
            prop_assert_eq!(diff, "");
        } else {
            prop_assert_eq!(apply(&old, &diff), new);
        }
    }
}
