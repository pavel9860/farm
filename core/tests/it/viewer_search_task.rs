//! Viewer search on a worker thread: the caller never blocks, the search
//! can be cancelled, and it finds exactly what the synchronous search finds.

use farm_core::viewer::{Direction, FileViewer, SearchOutcome, SearchQuery, SearchTask};
use proptest::prelude::*;
use std::fs::OpenOptions;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const SIZE: u64 = 64 * 1024 * 1024;
const NEEDLE: &[u8] = b"needle-at-the-end";

fn query(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.into(),
        ..SearchQuery::default()
    }
}

/// A sparse file of `SIZE` bytes: a line of text, a hole, the needle last.
fn sparse_with_needle_at_end(dir: &Path) -> PathBuf {
    let path = dir.join("big.log");
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    writeln!(f, "first line").unwrap();
    f.set_len(SIZE).unwrap();
    f.seek(SeekFrom::Start(SIZE - NEEDLE.len() as u64)).unwrap();
    f.write_all(NEEDLE).unwrap();
    path
}

fn wait(task: &mut SearchTask) -> SearchOutcome {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(outcome) = task.poll() {
            return outcome;
        }
        assert!(Instant::now() < deadline, "search did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn search_task_returns_at_once_and_finds_the_needle_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = sparse_with_needle_at_end(dir.path());
    let mut viewer = FileViewer::open(&path).unwrap();

    let started = Instant::now();
    let mut task = viewer
        .search_task(&query("needle-at-the-end"), Direction::Forward)
        .unwrap();
    let first_poll = task.poll();
    let elapsed = started.elapsed();
    assert!(first_poll.is_none(), "the search cannot be done already");
    assert!(
        elapsed < Duration::from_millis(50),
        "blocked for {elapsed:?}"
    );

    let hit = wait(&mut task).unwrap().expect("needle found");
    assert_eq!(hit.offset, SIZE - NEEDLE.len() as u64);
    assert_eq!(hit.len, NEEDLE.len());
    assert!(!hit.wrapped);
    assert!(task.is_finished() && task.poll().is_none());
    assert_eq!(viewer.current_match(), None, "the viewer is untouched");

    viewer.apply_hit(&hit).unwrap();
    assert_eq!(viewer.current_match(), Some((hit.offset, hit.len)));
    let rows = viewer.visible(24, 80).unwrap();
    assert!(rows.iter().any(|r| r.highlight.is_some()), "hit on screen");
}

#[test]
fn cancel_stops_the_search_and_progress_advances() {
    let dir = tempfile::tempdir().unwrap();
    let path = sparse_with_needle_at_end(dir.path());
    let viewer = FileViewer::open(&path).unwrap();
    let mut task = viewer
        .search_task(&query("absent"), Direction::Forward)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while task.progress() == 0.0 {
        assert!(Instant::now() < deadline, "no progress reported");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(task.progress() < 1.0);

    let cancelled_at = Instant::now();
    task.cancel();
    let err = wait(&mut task).unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(cancelled_at.elapsed() < Duration::from_secs(10));
}

#[test]
fn empty_query_finds_nothing_without_a_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    std::fs::write(&path, "text").unwrap();
    let viewer = FileViewer::open(&path).unwrap();
    let mut task = viewer.search_task(&query(""), Direction::Forward).unwrap();
    assert!(matches!(task.poll(), Some(Ok(None))));
}

fn arb_case() -> impl Strategy<Value = (Vec<u8>, String, bool, bool, usize, bool)> {
    let hay = prop::collection::vec(prop::sample::select(b"aAb _\nxy".to_vec()), 0..300);
    let needle = "[aAbxy _]{1,4}";
    (
        hay,
        needle,
        any::<bool>(),
        any::<bool>(),
        0usize..4,
        any::<bool>(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Repeated searches through the worker give the same hits, in the same
    /// order, as the synchronous search on an identical viewer.
    #[test]
    fn task_results_match_the_synchronous_search(
        (hay, text, case_sensitive, whole_words, repeats, backward) in arb_case()
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hay");
        std::fs::write(&path, &hay).unwrap();
        let q = SearchQuery { text, case_sensitive, whole_words, hex_bytes: None };
        let direction = if backward { Direction::Backward } else { Direction::Forward };
        let mut sync = FileViewer::open(&path).unwrap();
        let mut worker = FileViewer::open(&path).unwrap();
        let never = AtomicBool::new(false);
        for _ in 0..=repeats {
            let expected = sync.search(&q, direction, &never).unwrap();
            let mut task = worker.search_task(&q, direction).unwrap();
            let got = wait(&mut task).unwrap();
            prop_assert_eq!(got, expected);
            if let Some(hit) = got {
                worker.apply_hit(&hit).unwrap();
            }
            prop_assert_eq!(worker.current_match(), sync.current_match());
            prop_assert_eq!(worker.top(), sync.top());
        }
    }
}
