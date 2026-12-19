//! Line diffs in unified format, for looking at what changed in a file.
//!
//! A Myers diff over lines after trimming the common head and tail. Input
//! is bounded: files larger than [`MAX_BYTES`], binary files and edits
//! longer than [`MAX_EDITS`] lines are reported in words instead of shown.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Largest file diffed, in bytes.
pub const MAX_BYTES: u64 = 8 << 20;

/// Most added plus removed lines a diff may need.
pub const MAX_EDITS: usize = 1500;

/// Lines of context around each change.
pub const CONTEXT: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep,
    Del,
    Add,
}

/// The shortest edit script from `a` to `b` (both without their common
/// head and tail), or `None` when it needs more than [`MAX_EDITS`].
fn myers(a: &[&str], b: &[&str]) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m).min(MAX_EDITS as isize);
    let offset = max + 1;
    let mut v = vec![0isize; (2 * max + 3) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'search: for d in 0..=max {
        trace.push(v.clone());
        for k in (-d..=d).step_by(2) {
            let down =
                k == -d || (k != d && v[(offset + k - 1) as usize] < v[(offset + k + 1) as usize]);
            let mut x = if down {
                v[(offset + k + 1) as usize]
            } else {
                v[(offset + k - 1) as usize] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(offset + k) as usize] = x;
            if x >= n && y >= m {
                break 'search;
            }
        }
        if d == max {
            return None;
        }
    }
    let (mut x, mut y) = (n, m);
    let mut ops = Vec::new();
    for d in (0..trace.len() as isize).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let down =
            k == -d || (k != d && v[(offset + k - 1) as usize] < v[(offset + k + 1) as usize]);
        let prev_k = if down { k + 1 } else { k - 1 };
        let prev_x = v[(offset + prev_k) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(Op::Keep);
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            ops.push(if down { Op::Add } else { Op::Del });
        }
        x = prev_x;
        y = prev_y;
    }
    ops.reverse();
    Some(ops)
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn with_newline(line: &str) -> String {
    if line.ends_with('\n') {
        line.to_owned()
    } else {
        format!("{line}\n\\ No newline at end of file\n")
    }
}

/// A unified diff from `old` to `new` with `context` lines around each
/// change; empty when they are equal. `None` when the edit is longer than
/// [`MAX_EDITS`].
pub fn unified(
    old: &str,
    new: &str,
    old_label: &str,
    new_label: &str,
    context: usize,
) -> Option<String> {
    if old == new {
        return Some(String::new());
    }
    let (a, b) = (lines(old), lines(new));
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mid = myers(&a[head..a.len() - tail], &b[head..b.len() - tail])?;
    let mut script = vec![Op::Keep; head];
    script.extend(mid);
    script.extend(vec![Op::Keep; tail]);

    let mut out = format!("--- {old_label}\n+++ {new_label}\n");
    let (mut ai, mut bi) = (0usize, 0usize);
    let mut at = 0;
    while at < script.len() {
        let Some(first) = script[at..]
            .iter()
            .position(|o| *o != Op::Keep)
            .map(|p| at + p)
        else {
            break;
        };
        let start = first.saturating_sub(context).max(at.min(first));
        let mut end = first;
        let mut quiet = 0;
        for (i, op) in script.iter().enumerate().skip(first) {
            if *op == Op::Keep {
                quiet += 1;
                if quiet > 2 * context {
                    break;
                }
            } else {
                quiet = 0;
                end = i + 1;
            }
        }
        let end = (end + context).min(script.len());
        let mut skip_a = 0;
        let mut skip_b = 0;
        for op in &script[at..start] {
            match op {
                Op::Keep => {
                    skip_a += 1;
                    skip_b += 1;
                }
                Op::Del => skip_a += 1,
                Op::Add => skip_b += 1,
            }
        }
        ai += skip_a;
        bi += skip_b;
        let (a_start, b_start) = (ai, bi);
        let mut body = String::new();
        let (mut a_len, mut b_len) = (0, 0);
        for op in &script[start..end] {
            match op {
                Op::Keep => {
                    body += &format!(" {}", with_newline(a[ai]));
                    ai += 1;
                    bi += 1;
                    a_len += 1;
                    b_len += 1;
                }
                Op::Del => {
                    body += &format!("-{}", with_newline(a[ai]));
                    ai += 1;
                    a_len += 1;
                }
                Op::Add => {
                    body += &format!("+{}", with_newline(b[bi]));
                    bi += 1;
                    b_len += 1;
                }
            }
        }
        let first_line = |s: usize, len: usize| if len == 0 { s } else { s + 1 };
        out += &format!(
            "@@ -{},{a_len} +{},{b_len} @@\n",
            first_line(a_start, a_len),
            first_line(b_start, b_len)
        );
        out += &body;
        at = end;
    }
    Some(out)
}

fn read_text(path: &Path) -> io::Result<Result<String, &'static str>> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() > MAX_BYTES {
        return Ok(Err("file is too large to diff"));
    }
    let mut bytes = Vec::new();
    file.by_ref().take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Ok(Err("binary file"));
    }
    Ok(Ok(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The diff of two files as text for a viewer. A missing side (`None`) is
/// an empty file, so an added or deleted file shows as all `+` or `-`.
/// Binary or oversized files, and edits too long to show, give one line
/// saying so.
pub fn diff_files(
    old: Option<&Path>,
    new: Option<&Path>,
    old_label: &str,
    new_label: &str,
) -> io::Result<String> {
    let side = |p: Option<&Path>| match p {
        Some(p) => read_text(p),
        None => Ok(Ok(String::new())),
    };
    let (old_text, new_text) = match (side(old)?, side(new)?) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => return Ok(format!("{new_label}: {why}\n")),
    };
    Ok(
        match unified(&old_text, &new_text, old_label, new_label, CONTEXT) {
            Some(text) if text.is_empty() => format!("{new_label}: no differences\n"),
            Some(text) => text,
            None => format!("{new_label}: changed too much to show a diff\n"),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(a: &str, b: &str) -> String {
        unified(a, b, "a", "b", 1).unwrap()
    }

    #[test]
    fn equal_text_has_no_diff() {
        assert_eq!(diff("x\ny\n", "x\ny\n"), "");
    }

    #[test]
    fn replaced_line_shows_context() {
        assert_eq!(
            diff("a\nb\nc\nd\ne\n", "a\nb\nX\nd\ne\n"),
            "--- a\n+++ b\n@@ -2,3 +2,3 @@\n b\n-c\n+X\n d\n"
        );
    }

    #[test]
    fn added_and_removed_lines() {
        assert_eq!(
            diff("", "one\ntwo\n"),
            "--- a\n+++ b\n@@ -0,0 +1,2 @@\n+one\n+two\n"
        );
        assert_eq!(
            diff("one\ntwo\n", ""),
            "--- a\n+++ b\n@@ -1,2 +0,0 @@\n-one\n-two\n"
        );
    }

    #[test]
    fn distant_changes_make_separate_hunks() {
        let a: String = (1..=20).map(|i| format!("line{i:02}\n")).collect();
        let b = a.replace("line02", "two").replace("line19", "nineteen");
        let d = unified(&a, &b, "a", "b", 1).unwrap();
        assert_eq!(d.matches("@@ -").count(), 2, "{d}");
    }

    #[test]
    fn missing_final_newline_is_marked() {
        assert!(diff("a\nb", "a\nb\n").contains("\\ No newline at end of file"));
    }

    #[test]
    fn huge_edits_are_refused() {
        let a: String = (0..MAX_EDITS + 10).map(|i| format!("a{i}\n")).collect();
        let b: String = (0..MAX_EDITS + 10).map(|i| format!("b{i}\n")).collect();
        assert!(unified(&a, &b, "a", "b", 3).is_none());
    }
}
