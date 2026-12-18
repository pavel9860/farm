//! Frecency: scoring with an injected clock, aging and the entry cap,
//! query matching and ranking, zoxide output merging, the `z` command,
//! persistence format.

use farm_core::dir_history::DirHistory;
use farm_core::frecency::{
    Frecency, MAX_ENTRIES, MAX_TOTAL_RANK, ZCommand, match_words, parse_z, parse_zoxide_scores,
};
use std::path::{Path, PathBuf};

const T0: u64 = 1_700_000_000;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn paths(db: &Frecency, query: &str, now: u64) -> Vec<PathBuf> {
    db.query(query, &[], now)
        .into_iter()
        .map(|m| m.path)
        .collect()
}

#[test]
fn score_is_rank_weighted_by_recency() {
    let mut db = Frecency::new();
    db.visit(Path::new("/a"), T0);
    db.visit(Path::new("/a"), T0);
    assert_eq!(db.score(Path::new("/a"), T0), Some(8.0));
    assert_eq!(db.score(Path::new("/a"), T0 + 2 * HOUR), Some(4.0));
    assert_eq!(db.score(Path::new("/a"), T0 + 2 * DAY), Some(1.0));
    assert_eq!(db.score(Path::new("/a"), T0 + 30 * DAY), Some(0.5));
    assert_eq!(db.score(Path::new("/nope"), T0), None);
}

#[test]
fn frequent_beats_rare_and_recent_beats_stale() {
    let mut db = Frecency::new();
    for _ in 0..5 {
        db.visit(Path::new("/work/proj"), T0);
    }
    db.visit(Path::new("/tmp/proj"), T0);
    assert_eq!(paths(&db, "proj", T0), [p("/work/proj"), p("/tmp/proj")]);

    // Three visits a month ago lose to one visit now.
    let mut db = Frecency::new();
    for _ in 0..3 {
        db.visit(Path::new("/old/x"), T0);
    }
    db.visit(Path::new("/new/x"), T0 + 30 * DAY);
    assert_eq!(paths(&db, "x", T0 + 30 * DAY), [p("/new/x"), p("/old/x")]);
}

#[test]
fn aging_scales_ranks_down_and_forgets_rare_directories() {
    let mut db = Frecency::new();
    db.visit(Path::new("/rare"), T0);
    let heavy = Path::new("/heavy");
    for _ in 0..MAX_TOTAL_RANK as usize - 1 {
        db.visit(heavy, T0);
    }
    assert!(db.score(Path::new("/rare"), T0).is_some(), "not aged yet");
    db.visit(heavy, T0);
    assert_eq!(db.score(Path::new("/rare"), T0), None, "rank fell below 1");
    let rank = db.score(heavy, T0).unwrap() / 4.0;
    assert!(
        rank < MAX_TOTAL_RANK * 0.91 && rank > MAX_TOTAL_RANK * 0.89,
        "{rank}"
    );
}

#[test]
fn the_database_is_capped_dropping_the_lowest_scores() {
    let mut db = Frecency::new();
    db.visit(Path::new("/keep"), T0);
    db.visit(Path::new("/keep"), T0);
    for i in 0..MAX_ENTRIES + 20 {
        db.visit(&p(&format!("/d/{i:05}")), T0 + i as u64);
    }
    assert_eq!(db.len(), MAX_ENTRIES);
    assert!(db.score(Path::new("/keep"), T0).is_some());
    assert!(db.score(Path::new("/d/01019"), T0).is_some());
}

#[test]
fn words_must_match_in_order_ignoring_case() {
    let w = |q: &str| -> Vec<String> { q.split_whitespace().map(str::to_lowercase).collect() };
    assert_eq!(match_words("/home/me/src/farm", &w("src farm")), Some(true));
    assert_eq!(match_words("/home/me/src/farm", &w("farm src")), None);
    assert_eq!(match_words("/home/me/src/farm", &w("me fa")), Some(true));
    assert_eq!(match_words("/home/me/src/farm", &w("src")), Some(false));
    assert_eq!(match_words("/home/me/src/farm", &w("")), Some(false));
    // The last word may match in the last component after an earlier hit.
    assert_eq!(match_words("/proj/a/proj", &w("proj")), Some(true));
    assert_eq!(match_words("/aa/a", &w("a a")), Some(true));
    let mut db = Frecency::new();
    db.visit(Path::new("/Home/Me/Projects"), T0);
    assert_eq!(paths(&db, "me PROJ", T0), [p("/Home/Me/Projects")]);
    assert!(paths(&db, "proj me", T0).is_empty());
}

#[test]
fn last_component_matches_rank_above_higher_scores() {
    let mut db = Frecency::new();
    for _ in 0..20 {
        db.visit(Path::new("/src/notes/misc"), T0);
    }
    db.visit(Path::new("/home/notes"), T0);
    assert_eq!(
        paths(&db, "notes", T0),
        [p("/home/notes"), p("/src/notes/misc")]
    );
    let m = db.query("notes", &[], T0);
    assert!(m[0].in_last_component && !m[1].in_last_component);
    // Empty query: plain frecency order.
    assert_eq!(paths(&db, "", T0), [p("/src/notes/misc"), p("/home/notes")]);
}

#[test]
#[cfg_attr(windows, ignore = "test data uses Unix absolute paths")]
fn zoxide_output_parses_and_merges() {
    let out = b"  12.5 /home/me/zox\n 3 /home/me/both\n  bad line\n4 relative/path\n 1.0e1 /sp ace/dir\r\n\nnan /x\n";
    let parsed = parse_zoxide_scores(out);
    assert_eq!(
        parsed,
        vec![
            (p("/home/me/zox"), 12.5),
            (p("/home/me/both"), 3.0),
            (p("/sp ace/dir"), 10.0),
        ]
    );
    let mut db = Frecency::new();
    db.visit(Path::new("/home/me/both"), T0);
    db.visit(Path::new("/home/me/mine"), T0);
    let ranked = db.query("me", &parsed, T0);
    let got: Vec<(PathBuf, f64)> = ranked.into_iter().map(|m| (m.path, m.score)).collect();
    assert_eq!(
        got,
        vec![
            (p("/home/me/zox"), 12.5),
            (p("/home/me/both"), 7.0),
            (p("/home/me/mine"), 4.0),
        ]
    );
}

#[cfg(unix)]
#[test]
fn zoxide_paths_keep_non_utf8_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let parsed = parse_zoxide_scores(b"2 /x/\xff\n");
    assert_eq!(parsed[0].0.as_os_str().as_bytes(), b"/x/\xff");
}

#[test]
fn z_command_lines_are_recognized() {
    assert_eq!(parse_z("z foo bar"), Some(ZCommand::Jump("foo bar".into())));
    assert_eq!(parse_z("  z   foo "), Some(ZCommand::Jump("foo".into())));
    assert_eq!(parse_z("z .."), Some(ZCommand::ChangeDir("..".into())));
    assert_eq!(parse_z("z /etc"), Some(ZCommand::ChangeDir("/etc".into())));
    assert_eq!(parse_z("z ~/x"), Some(ZCommand::ChangeDir("~/x".into())));
    assert_eq!(parse_z("z -"), Some(ZCommand::ChangeDir("-".into())));
    assert_eq!(parse_z("zi"), Some(ZCommand::Interactive(String::new())));
    assert_eq!(parse_z("zi pro"), Some(ZCommand::Interactive("pro".into())));
    assert_eq!(parse_z("z"), None);
    assert_eq!(parse_z("zip a.zip"), None);
    assert_eq!(parse_z("ls z"), None);
}

#[test]
#[cfg_attr(windows, ignore = "test data uses Unix absolute paths")]
fn database_text_round_trips_and_skips_bad_lines() {
    let mut db = Frecency::new();
    db.visit(Path::new("/a"), T0);
    db.visit(Path::new("/b\twith tab"), T0 + 5);
    db.visit(Path::new("/b\twith tab"), T0 + 9);
    let text = db.to_text();
    assert_eq!(text.lines().count(), 2);
    let (back, skipped) = Frecency::from_text(&text);
    assert_eq!(skipped, 0);
    assert_eq!(back, db);
    assert_eq!(back.score(Path::new("/b\twith tab"), T0 + 9), Some(8.0));

    let messy = format!("{text}garbage\n-1\t5\t/neg\n2\tx\t/badtime\n3\t4\trel\n\n");
    let (back, skipped) = Frecency::from_text(&messy);
    assert_eq!(skipped, 4);
    assert_eq!(back.len(), 2);
}

#[test]
#[cfg_attr(windows, ignore = "test data uses Unix absolute paths")]
fn folder_history_is_deduped_capped_and_round_trips() {
    let mut h = DirHistory::new(3);
    for d in ["/a", "/b", "/a", "/c", "/d"] {
        h.push(Path::new(d));
    }
    assert_eq!(h.dirs(), [p("/a"), p("/c"), p("/d")]);
    let (back, skipped) = DirHistory::from_text(&h.to_text(), 3);
    assert_eq!((back, skipped), (h.clone(), 0));
    let (smaller, _) = DirHistory::from_text(&h.to_text(), 2);
    assert_eq!(smaller.dirs(), [p("/c"), p("/d")]);
    let (partial, skipped) = DirHistory::from_text("/ok\nrelative\n/bad\\q\n\n/ok2\n", 10);
    assert_eq!(skipped, 2);
    assert_eq!(partial.dirs(), [p("/ok"), p("/ok2")]);
    h.remove(Path::new("/c"));
    assert_eq!(h.dirs(), [p("/a"), p("/d")]);
}
