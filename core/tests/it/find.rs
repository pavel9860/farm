//! Find: name masks, streamed content search, hidden/symlink handling,
//! error resilience and cancellation.

use farm_core::find::{FindOptions, FindSummary, find_in_tree};
use farm_core::glob::Mask;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn run(root: &Path, options: &FindOptions) -> (Vec<PathBuf>, FindSummary) {
    let mut found = Vec::new();
    let summary = find_in_tree(root, options, &AtomicBool::new(false), |p| found.push(p));
    found.sort();
    (found, summary)
}

fn by_name(mask: &str) -> FindOptions {
    FindOptions {
        name: Some(Mask::new(mask).unwrap()),
        ..FindOptions::default()
    }
}

fn by_content(needle: &str) -> FindOptions {
    FindOptions {
        content: Some(needle.to_owned()),
        ..FindOptions::default()
    }
}

#[test]
fn name_mask_matches_files_and_directories_at_any_depth() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("src/nested_rs")).unwrap();
    fs::write(t.path().join("top.rs"), "").unwrap();
    fs::write(t.path().join("src/nested_rs/deep.RS"), "").unwrap();
    fs::write(t.path().join("src/readme.md"), "").unwrap();

    let (found, summary) = run(t.path(), &by_name("*.rs,*_rs"));
    let expected: Vec<PathBuf> = ["src/nested_rs", "src/nested_rs/deep.RS", "top.rs"]
        .iter()
        .map(|p| t.path().join(p))
        .collect();
    assert_eq!(found, expected);
    assert_eq!(summary.matches, 3);
    assert_eq!(summary.dirs_scanned, 3);
    assert!(summary.errors.is_empty());
    assert!(!summary.cancelled);
}

#[test]
fn content_search_is_ascii_case_insensitive_by_default() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("hit.txt"), "say Hello there").unwrap();
    fs::write(t.path().join("miss.txt"), "goodbye").unwrap();
    fs::create_dir(t.path().join("hello_dir")).unwrap();

    let (found, _) = run(t.path(), &by_content("hello"));
    assert_eq!(
        found,
        vec![t.path().join("hit.txt")],
        "directories never match content"
    );

    let exact = FindOptions {
        case_sensitive: true,
        ..by_content("hello")
    };
    assert!(run(t.path(), &exact).0.is_empty());
}

#[test]
fn content_and_name_must_both_match() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.rs"), "fn main").unwrap();
    fs::write(t.path().join("a.txt"), "fn main").unwrap();
    let options = FindOptions {
        name: Some(Mask::new("*.rs").unwrap()),
        ..by_content("main")
    };
    assert_eq!(run(t.path(), &options).0, vec![t.path().join("a.rs")]);
}

#[test]
fn content_search_works_on_binary_files() {
    let t = tempfile::tempdir().unwrap();
    let mut data = vec![0xffu8, 0xfe, 0x00, 0x80];
    data.extend_from_slice(b"MAGIC");
    data.extend_from_slice(&[0xc3, 0x28, 0x00]);
    fs::write(t.path().join("blob.bin"), &data).unwrap();
    assert_eq!(
        run(t.path(), &by_content("magic")).0,
        vec![t.path().join("blob.bin")]
    );
}

#[test]
fn match_spanning_a_chunk_boundary_is_found() {
    let t = tempfile::tempdir().unwrap();
    for offset in [65_530usize, 65_536, 131_070] {
        let mut data = vec![b'x'; offset];
        data.extend_from_slice(b"NEEDLE-IN-HAYSTACK");
        data.extend(vec![b'y'; 100]);
        let name = format!("f{offset}");
        fs::write(t.path().join(&name), &data).unwrap();
    }
    let (found, _) = run(t.path(), &by_content("needle-in-haystack"));
    assert_eq!(found.len(), 3);
}

#[test]
fn oversized_files_are_not_content_searched() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("small"), "needle").unwrap();
    fs::write(t.path().join("large"), format!("needle{}", "z".repeat(100))).unwrap();
    let options = FindOptions {
        max_file_size_for_content: 50,
        ..by_content("needle")
    };
    assert_eq!(run(t.path(), &options).0, vec![t.path().join("small")]);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "hidden means a dot-name on Unix but a file attribute on Windows"
)]
fn skip_hidden_prunes_hidden_entries_and_their_subtrees() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join(".git")).unwrap();
    fs::write(t.path().join(".git/config.txt"), "").unwrap();
    fs::write(t.path().join(".env.txt"), "").unwrap();
    fs::write(t.path().join("plain.txt"), "").unwrap();
    let options = FindOptions {
        skip_hidden: true,
        ..by_name("*.txt")
    };
    assert_eq!(run(t.path(), &options).0, vec![t.path().join("plain.txt")]);
    assert_eq!(run(t.path(), &by_name("*.txt")).0.len(), 3);
}

#[test]
fn missing_root_is_reported_not_fatal() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("absent");
    let (found, summary) = run(&root, &FindOptions::default());
    assert!(found.is_empty());
    assert_eq!(summary.errors.len(), 1);
    assert_eq!(summary.errors[0].0, root);
    assert_eq!(summary.dirs_scanned, 0);
}

#[test]
fn directory_vanishing_mid_walk_is_recorded_and_the_walk_continues() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("doomed")).unwrap();
    fs::write(t.path().join("doomed/lost.txt"), "").unwrap();
    fs::create_dir(t.path().join("fine")).unwrap();
    fs::write(t.path().join("fine/kept.txt"), "").unwrap();
    fs::write(t.path().join("top.txt"), "").unwrap();

    // The walk reports "doomed" before reading it; deleting it from the
    // callback makes the later read fail (works even when running as root).
    let doomed = t.path().join("doomed");
    let mut found = Vec::new();
    let summary = find_in_tree(
        t.path(),
        &FindOptions::default(),
        &AtomicBool::new(false),
        |p| {
            if p == doomed {
                fs::remove_dir_all(&p).unwrap();
            }
            found.push(p);
        },
    );

    assert!(found.contains(&t.path().join("fine/kept.txt")));
    assert!(found.contains(&t.path().join("top.txt")));
    assert!(!found.contains(&t.path().join("doomed/lost.txt")));
    assert_eq!(summary.errors.len(), 1);
    assert_eq!(summary.errors[0].0, doomed);
    assert!(!summary.cancelled);
}

#[cfg(unix)]
#[test]
fn unreadable_directory_is_recorded_and_the_walk_continues() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions and only reads process state.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: running as root, directory permissions are not enforced");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("locked")).unwrap();
    fs::write(t.path().join("locked/secret.txt"), "").unwrap();
    fs::write(t.path().join("open.txt"), "").unwrap();
    fs::set_permissions(t.path().join("locked"), fs::Permissions::from_mode(0o000)).unwrap();

    let (found, summary) = run(t.path(), &by_name("*.txt"));
    fs::set_permissions(t.path().join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(found, vec![t.path().join("open.txt")]);
    assert_eq!(summary.errors.len(), 1);
    assert_eq!(summary.errors[0].0, t.path().join("locked"));
}

#[cfg(unix)]
#[test]
fn special_files_are_skipped_by_content_search() {
    let t = tempfile::tempdir().unwrap();
    let _l = std::os::unix::net::UnixListener::bind(t.path().join("sock")).unwrap();
    fs::write(t.path().join("real"), "data").unwrap();
    let (found, summary) = run(t.path(), &by_content("data"));
    assert_eq!(found, vec![t.path().join("real")]);
    assert!(summary.errors.is_empty());
}

#[cfg(unix)]
#[test]
fn symlinks_are_leaves_unless_followed() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("real")).unwrap();
    fs::write(t.path().join("real/inside.txt"), "").unwrap();
    std::os::unix::fs::symlink(t.path().join("real"), t.path().join("via")).unwrap();

    let (found, _) = run(t.path(), &by_name("inside.txt"));
    assert_eq!(found, vec![t.path().join("real/inside.txt")]);

    let follow = FindOptions {
        follow_symlinks: true,
        ..by_name("inside.txt")
    };
    let (found, _) = run(t.path(), &follow);
    assert_eq!(
        found.len(),
        1,
        "the same directory is walked once: {found:?}"
    );
}

#[cfg(unix)]
#[test]
fn symlink_cycles_terminate_when_following() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("a/b")).unwrap();
    fs::write(t.path().join("a/b/leaf.txt"), "").unwrap();
    std::os::unix::fs::symlink(t.path(), t.path().join("a/b/up")).unwrap();
    std::os::unix::fs::symlink("self", t.path().join("self")).unwrap();
    let options = FindOptions {
        follow_symlinks: true,
        ..by_name("*.txt")
    };
    let (found, summary) = run(t.path(), &options);
    assert_eq!(found, vec![t.path().join("a/b/leaf.txt")]);
    assert_eq!(summary.dirs_scanned, 3);
}

#[test]
fn cancellation_stops_the_walk() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..20 {
        fs::write(t.path().join(format!("f{i}")), "").unwrap();
    }
    let cancel = AtomicBool::new(true);
    let mut calls = 0;
    let summary = find_in_tree(t.path(), &FindOptions::default(), &cancel, |_| calls += 1);
    assert!(summary.cancelled);
    assert_eq!(calls, 0);
    assert_eq!(summary.matches, 0);
}

#[test]
fn no_criteria_lists_everything() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/f"), "").unwrap();
    let (found, summary) = run(t.path(), &FindOptions::default());
    assert_eq!(found, vec![t.path().join("d"), t.path().join("d/f")]);
    assert_eq!(summary.matches, 2);
}
