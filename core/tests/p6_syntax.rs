//! Syntax highlighting in the viewer: roles reach the rows, the worker's
//! work stays bounded on huge files, and rendering never waits for it.

use farm_core::viewer::{
    FileViewer, MAX_CATCHUP, MAX_CHECKPOINTS, SyntaxRole, SyntaxStatus, ViewRow,
};
use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(60);

fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, text).unwrap();
    p
}

/// Polls and re-renders until `done` holds for the rows, or panics.
fn wait_rows(
    v: &mut FileViewer,
    h: u16,
    w: u16,
    done: impl Fn(&[ViewRow]) -> bool,
) -> Vec<ViewRow> {
    let start = Instant::now();
    loop {
        v.poll_syntax();
        let rows = v.visible(h, w).unwrap();
        if done(&rows) {
            return rows;
        }
        assert!(start.elapsed() < WAIT, "timed out: {:?}", v.syntax_status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn role_of(row: &ViewRow, needle: &str) -> Option<SyntaxRole> {
    let at = row.text.find(needle)?;
    row.styles
        .iter()
        .find(|(r, _)| r.contains(&at))
        .map(|(_, role)| *role)
}

#[test]
fn rust_rows_get_roles() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(
        dir.path(),
        "a.rs",
        "// hello\nfn main() {\n    let s = \"str\";\n    let n = 42;\n}\n",
    );
    let mut v = FileViewer::open(&p).unwrap();
    v.set_syntax(true, u64::MAX).unwrap();
    let rows = wait_rows(&mut v, 10, 40, |rows| {
        rows.iter().all(|r| !r.styles.is_empty())
    });
    assert_eq!(v.syntax_status(), SyntaxStatus::Active("Rust".into()));
    assert_eq!(role_of(&rows[0], "hello"), Some(SyntaxRole::Comment));
    assert_eq!(role_of(&rows[1], "fn"), Some(SyntaxRole::Keyword));
    assert_eq!(role_of(&rows[2], "str"), Some(SyntaxRole::String));
    assert_eq!(role_of(&rows[3], "42"), Some(SyntaxRole::Number));
    // Styles never reach past the text and never overlap.
    for row in &rows {
        let mut end = 0;
        for (r, _) in &row.styles {
            assert!(r.start >= end && r.end <= row.text.len() && r.start < r.end);
            end = r.end;
        }
    }
    // Toggling off drops the styles at once.
    v.toggle_syntax().unwrap();
    assert_eq!(v.syntax_status(), SyntaxStatus::Off);
    assert!(
        v.visible(10, 40)
            .unwrap()
            .iter()
            .all(|r| r.styles.is_empty())
    );
}

#[test]
fn plain_text_minified_and_oversized_files_stay_plain() {
    let dir = tempfile::tempdir().unwrap();
    let txt = write(dir.path(), "notes.txt", "just words\n");
    let min = write(
        dir.path(),
        "app.min.js",
        &format!("var a={};\n", "1+".repeat(10_000) + "1"),
    );
    let big = write(dir.path(), "big.rs", "fn x() {}\n");
    for (path, max, why) in [
        (&txt, u64::MAX, "plain text"),
        (&min, u64::MAX, "long lines"),
        (&big, 4, "file too large"),
    ] {
        let mut v = FileViewer::open(path).unwrap();
        v.set_syntax(true, max).unwrap();
        let start = Instant::now();
        while v.syntax_status() == SyntaxStatus::Loading {
            v.poll_syntax();
            v.visible(5, 40).unwrap();
            assert!(start.elapsed() < WAIT);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            v.syntax_status(),
            SyntaxStatus::Plain(why.into()),
            "{path:?}"
        );
        assert!(
            v.visible(5, 40)
                .unwrap()
                .iter()
                .all(|r| r.styles.is_empty())
        );
    }
}

#[test]
fn shebang_selects_grammar_without_extension() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "run", "#!/bin/bash\necho hi # note\n");
    let mut v = FileViewer::open(&p).unwrap();
    v.set_syntax(true, u64::MAX).unwrap();
    let rows = wait_rows(&mut v, 5, 40, |rows| {
        rows.len() == 2 && !rows[1].styles.is_empty()
    });
    assert!(matches!(v.syntax_status(), SyntaxStatus::Active(_)));
    assert_eq!(role_of(&rows[1], "note"), Some(SyntaxRole::Comment));
}

/// A 1 GiB file: text at both ends, a hole in between. Jumping to the end
/// must parse a bounded amount, and every frame must render quickly while
/// the worker runs.
#[test]
fn jump_to_end_of_huge_file_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("huge.rs");
    let chunk: String = (0..20_000)
        .map(|i| format!("fn f{i}(x: u32) -> u32 {{ x + {i} }} // c\n"))
        .collect();
    let mut f = File::create(&p).unwrap();
    f.write_all(chunk.as_bytes()).unwrap();
    let len: u64 = 1 << 30;
    f.seek(SeekFrom::Start(len - chunk.len() as u64)).unwrap();
    f.write_all(chunk.as_bytes()).unwrap();
    drop(f);
    assert_eq!(fs::metadata(&p).unwrap().len(), len);

    let mut v = FileViewer::open(&p).unwrap();
    v.set_syntax(true, u64::MAX).unwrap();
    wait_rows(&mut v, 40, 100, |rows| {
        rows.iter().all(|r| !r.styles.is_empty())
    });

    let started = Instant::now();
    v.end(40).unwrap();
    let mut worst = Duration::ZERO;
    let mut frames = 0u32;
    let rows = loop {
        v.poll_syntax();
        let t = Instant::now();
        let rows = v.visible(40, 100).unwrap();
        worst = worst.max(t.elapsed());
        frames += 1;
        if rows.iter().all(|r| !r.styles.is_empty()) {
            break rows;
        }
        assert!(started.elapsed() < WAIT, "end never highlighted");
        std::thread::sleep(Duration::from_millis(2));
    };
    let took = started.elapsed();
    assert!(rows.last().unwrap().text.starts_with("fn f19999"));
    let (parsed, checkpoints) = v.syntax_stats().unwrap();
    eprintln!(
        "end of 1 GiB: highlighted after {took:?}, {frames} frames, worst frame {worst:?}, \
         {parsed} bytes parsed, {checkpoints} checkpoints"
    );
    // The first page plus one resync window plus read-ahead, not the file.
    assert!(parsed < 4 * MAX_CATCHUP, "parsed {parsed} bytes");
    assert!(checkpoints <= MAX_CHECKPOINTS as u64);
    assert!(worst < Duration::from_millis(50), "a frame took {worst:?}");

    // Paging back up through the end region reuses saved states.
    for _ in 0..20 {
        v.page(-1, 40).unwrap();
        wait_rows(&mut v, 40, 100, |rows| {
            rows.iter().all(|r| !r.styles.is_empty())
        });
    }
    let (after, _) = v.syntax_stats().unwrap();
    assert!(
        after - parsed < 4 * MAX_CATCHUP,
        "paging parsed {}",
        after - parsed
    );
}

#[test]
fn follow_growth_highlights_new_rows() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "log.rs", "fn a() {}\n");
    let mut v = FileViewer::open(&p).unwrap();
    v.set_syntax(true, u64::MAX).unwrap();
    wait_rows(&mut v, 5, 40, |rows| {
        rows.iter().all(|r| !r.styles.is_empty())
    });
    let mut f = fs::OpenOptions::new().append(true).open(&p).unwrap();
    f.write_all(b"// added\n").unwrap();
    v.reload().unwrap();
    let rows = wait_rows(&mut v, 5, 40, |rows| {
        rows.len() == 2 && rows.iter().all(|r| !r.styles.is_empty())
    });
    assert_eq!(role_of(&rows[1], "added"), Some(SyntaxRole::Comment));
}
