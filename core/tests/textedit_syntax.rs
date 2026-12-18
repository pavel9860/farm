//! Editor highlighting: grammar choice, roles, and edits invalidating state.

use farm_core::textedit_syntax::{CHECKPOINT_ROWS, EditorHighlighter, role_at};
use farm_core::viewer::SyntaxRole;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

#[test]
fn rust_keywords_strings_and_comments_get_roles() {
    let src = lines("fn main() {\n    let s = \"hi\"; // note\n}");
    let mut h = EditorHighlighter::for_file("x.rs", &src[0]).unwrap();
    let rows = h.rows(&src, 0, 3);
    assert_eq!(rows.len(), 3);
    assert_eq!(role_at(&rows[0], 0), Some(SyntaxRole::Keyword), "fn");
    let quote = src[1].find('"').unwrap();
    assert_eq!(role_at(&rows[1], quote + 1), Some(SyntaxRole::String));
    let slash = src[1].find("//").unwrap();
    assert_eq!(role_at(&rows[1], slash + 3), Some(SyntaxRole::Comment));
}

#[test]
fn plain_files_have_no_highlighter() {
    assert!(EditorHighlighter::for_file("notes.txt", "hello").is_none());
    assert!(
        EditorHighlighter::for_file("script", "#!/bin/sh").is_some(),
        "by first line"
    );
}

#[test]
fn multi_line_state_carries_across_checkpoints_and_edits_invalidate_it() {
    let mut src: Vec<String> = vec!["/* open".into()];
    src.extend((0..CHECKPOINT_ROWS * 2).map(|i| format!("still comment {i}")));
    src.push("*/ fn after() {}".into());
    let mut h = EditorHighlighter::for_file("x.c", "").unwrap();
    let mid = CHECKPOINT_ROWS + 5;
    let rows = h.rows(&src, mid, 1);
    assert_eq!(
        role_at(&rows[0], 3),
        Some(SyntaxRole::Comment),
        "window starts inside a comment"
    );

    src[0] = "// closed".into();
    h.invalidate(0);
    let rows = h.rows(&src, mid, 1);
    assert_ne!(
        role_at(&rows[0], 3),
        Some(SyntaxRole::Comment),
        "state re-derived after the edit"
    );
}

#[test]
fn windows_past_the_end_and_overlong_lines_are_safe() {
    let mut src = lines("let x = 1;");
    src.push("x".repeat(10_000));
    let mut h = EditorHighlighter::for_file("a.js", "").unwrap();
    assert_eq!(h.rows(&src, 1, 50).len(), 1);
    assert!(h.rows(&src, 9, 5).is_empty());
    assert!(h.rows(&[], 0, 5).is_empty());
}
