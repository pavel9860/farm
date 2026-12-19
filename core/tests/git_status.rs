//! Git status: porcelain v2 parsing from fixtures, per-folder marks, and a
//! real repository when git is installed.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain

use farm_core::git::{DirStatus, GitKind, GitMark, diff, parse, run};
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn rec(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend_from_slice(p);
        out.push(0);
    }
    out
}

const SHA: &str = "1234567890123456789012345678901234567890";

fn fixture() -> Vec<u8> {
    let ord = |xy: &str, path: &str| format!("1 {xy} N... 100644 100644 100644 {SHA} {SHA} {path}");
    rec(&[
        format!("# branch.oid {SHA}").as_bytes(),
        b"# branch.head main",
        b"# branch.upstream origin/main",
        b"# branch.ab +2 -1",
        ord(".M", "src/lib.rs").as_bytes(),
        ord("M.", "README.md").as_bytes(),
        ord("A.", "with space/new file.txt").as_bytes(),
        ord(".M", "odd\nname").as_bytes(),
        format!("1 .M SC.. 160000 160000 160000 {SHA} {SHA} vendor/sub").as_bytes(),
        format!("2 R. N... 100644 100644 100644 {SHA} {SHA} R100 docs/new name.md").as_bytes(),
        b"docs/old name.md",
        format!("u UU N... 100644 100644 100644 100644 {SHA} {SHA} {SHA} conflict.c").as_bytes(),
        b"? notes.txt",
        b"? scratch/",
        b"? src/deep/x.rs",
        b"! target/",
        b"! src/gen.o",
    ])
}

#[test]
fn parses_every_record_kind() {
    let report = parse(&fixture()).unwrap();
    assert_eq!(report.branch.head.as_deref(), Some("main"));
    assert_eq!(report.branch.ahead_behind, Some((2, 1)));
    assert_eq!(report.branch.label(), "main ↑2 ↓1");
    let paths: Vec<String> = report
        .records
        .iter()
        .map(|r| String::from_utf8_lossy(&r.path).into_owned())
        .collect();
    assert_eq!(
        paths,
        [
            "src/lib.rs",
            "README.md",
            "with space/new file.txt",
            "odd\nname",
            "vendor/sub",
            "docs/new name.md",
            "conflict.c",
            "notes.txt",
            "scratch/",
            "src/deep/x.rs",
            "target/",
            "src/gen.o",
        ]
    );
    let rename = &report.records[5];
    assert_eq!(rename.orig.as_deref(), Some(&b"docs/old name.md"[..]));
    assert_eq!(rename.mark.code(), ['R', ' ']);
    assert!(report.records[6].mark.conflicted);
    assert_eq!(report.records[6].mark.code(), ['U', 'U']);
}

#[test]
fn root_folder_marks_and_aggregation() {
    let report = parse(&fixture()).unwrap();
    let st = DirStatus::from_report(&report, b"");
    let mark = |n: &str| st.mark(OsStr::new(n));
    assert_eq!(mark("README.md").unwrap().code(), ['M', ' ']);
    assert_eq!(mark("README.md").unwrap().kind(), Some(GitKind::Staged));
    assert_eq!(mark("odd\nname").unwrap().code(), [' ', 'M']);
    assert_eq!(mark("notes.txt").unwrap().code(), ['?', '?']);
    assert_eq!(mark("scratch").unwrap().code(), ['?', '?']);
    assert_eq!(mark("target").unwrap().kind(), Some(GitKind::Ignored));
    assert_eq!(
        mark("conflict.c").unwrap().kind(),
        Some(GitKind::Conflicted)
    );
    // src: a modified file, an untracked file deeper down, an ignored one
    // (which does not count).
    let src = mark("src").unwrap();
    assert_eq!(src.kind(), Some(GitKind::Modified));
    assert!(src.untracked && !src.ignored);
    assert_eq!(src.code(), [' ', 'M']);
    assert_eq!(src.brief(), Some('M'));
    // A folder with only a staged file inside.
    let ws = mark("with space").unwrap();
    assert_eq!(ws.code(), ['M', ' ']);
    assert_eq!(ws.brief(), Some('+'));
    // The rename's folder.
    assert_eq!(mark("docs").unwrap().kind(), Some(GitKind::Staged));
    // The submodule's parent folder.
    assert_eq!(mark("vendor").unwrap().kind(), Some(GitKind::Modified));
    assert_eq!(mark("clean.txt"), None);
}

#[test]
fn subfolder_marks_and_inherited_states() {
    let report = parse(&fixture()).unwrap();
    let src = DirStatus::from_report(&report, b"src/");
    assert_eq!(src.mark(OsStr::new("lib.rs")).unwrap().code(), [' ', 'M']);
    assert_eq!(src.mark(OsStr::new("deep")).unwrap().code(), ['?', '?']);
    assert_eq!(src.mark(OsStr::new("gen.o")).unwrap().code(), ['!', '!']);
    let vendor = DirStatus::from_report(&report, b"vendor/");
    assert_eq!(
        vendor.mark(OsStr::new("sub")).unwrap().kind(),
        Some(GitKind::Modified)
    );
    // Inside an ignored folder every entry is ignored, however deep.
    let inside = DirStatus::from_report(&report, b"target/debug/");
    assert_eq!(
        inside.mark(OsStr::new("anything")).unwrap().kind(),
        Some(GitKind::Ignored)
    );
    let untracked = DirStatus::from_report(&report, b"scratch/");
    assert_eq!(untracked.mark(OsStr::new("a")).unwrap().code(), ['?', '?']);
    assert!(DirStatus::from_report(&report, b"elsewhere/").is_empty());
}

#[test]
fn detached_and_initial_branches() {
    let detached = parse(&rec(&[
        format!("# branch.oid {SHA}").as_bytes(),
        b"# branch.head (detached)",
    ]))
    .unwrap();
    assert_eq!(detached.branch.label(), "(detached 1234567)");
    let initial = parse(&rec(&[b"# branch.oid (initial)", b"# branch.head main"])).unwrap();
    assert_eq!(initial.branch.oid, None);
    assert_eq!(initial.branch.label(), "main");
}

#[test]
fn malformed_records_are_errors_and_unknown_ones_skipped() {
    assert!(parse(&rec(&[b"1 .M N..."])).is_err());
    assert!(parse(&rec(&[b"?"])).is_err());
    let r = format!("2 R. N... 100644 100644 100644 {SHA} {SHA} R100 new");
    assert!(parse(&rec(&[r.as_bytes()])).is_err());
    assert!(parse(&rec(&[b"1 XYZ N... a b c d e path"])).is_err());
    assert_eq!(
        parse(&rec(&[b"x future record kind"])).unwrap().records,
        vec![]
    );
    assert_eq!(parse(b"").unwrap().records, vec![]);
    assert_eq!(GitMark::default().kind(), None);
}

/// Puts the real git executable first on `PATH`, once per test binary:
/// some sandboxes put a `git` wrapper there that blanks repository
/// programs itself, which would hide what farm's own runner does.
fn use_real_git() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let real = std::env::split_paths(&path)
            .map(|d| d.join("git"))
            .find(|g| std::fs::read(g).is_ok_and(|b| b.starts_with(b"\x7fELF")));
        let Some(real) = real else { return };
        let Some(dir) = real.parent() else { return };
        let mut dirs = vec![dir.to_path_buf()];
        dirs.extend(std::env::split_paths(&path));
        let joined = std::env::join_paths(dirs).unwrap();
        // SAFETY: runs once, before any test in this binary spawns git.
        unsafe { std::env::set_var("PATH", joined) };
    });
}

fn git_available() -> bool {
    use_real_git();
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=trunk",
        ])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn real_repository() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join(".gitignore"), "*.log\nbuild/\n").unwrap();
    std::fs::write(root.join("tracked.txt"), "a\n").unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/inner.txt"), "b\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "init"]);
    std::fs::write(root.join("tracked.txt"), "changed\n").unwrap();
    std::fs::write(root.join("sub/inner.txt"), "staged\n").unwrap();
    git(root, &["add", "sub/inner.txt"]);
    std::fs::write(root.join("new file.txt"), "u\n").unwrap();
    std::fs::write(root.join("debug.log"), "i\n").unwrap();
    std::fs::create_dir(root.join("build")).unwrap();
    std::fs::write(root.join("build/out"), "o\n").unwrap();

    let cancel = AtomicBool::new(false);
    let st = run(root, Duration::from_secs(20), &cancel)
        .unwrap()
        .expect("a work tree");
    assert_eq!(st.branch.head.as_deref(), Some("trunk"));
    let mark = |n: &str| st.mark(OsStr::new(n)).map(|m| m.kind());
    assert_eq!(mark("tracked.txt"), Some(Some(GitKind::Modified)));
    assert_eq!(mark("sub"), Some(Some(GitKind::Staged)));
    assert_eq!(mark("new file.txt"), Some(Some(GitKind::Untracked)));
    assert_eq!(mark("debug.log"), Some(Some(GitKind::Ignored)));
    assert_eq!(mark("build"), Some(Some(GitKind::Ignored)));
    assert_eq!(mark(".gitignore"), None);

    let sub = run(&root.join("sub"), Duration::from_secs(20), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(
        sub.mark(OsStr::new("inner.txt")).unwrap().code(),
        ['M', ' ']
    );

    let outside = tempfile::tempdir().unwrap();
    assert_eq!(
        run(outside.path(), Duration::from_secs(20), &cancel).unwrap(),
        None
    );
    // Inside .git there is no work tree.
    assert_eq!(
        run(&root.join(".git"), Duration::from_secs(20), &cancel).unwrap(),
        None
    );

    let cancelled = AtomicBool::new(true);
    let err = run(root, Duration::from_secs(20), &cancelled).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
}

/// A repository whose `filter=evil` clean command re-hashes `a.txt` when
/// git looks at it: committed with an mtime in the future (so its index
/// entry stays racily clean and git compares contents), then rewritten
/// with the same size and an old mtime. `core.checkStat=default` overrides a global `minimal`, which
/// would let git skip the re-hash (sandboxes set it). `configure` adds the
/// driver; the marker file appears when the command runs.
fn hostile_repo(root: &Path, marker: &Path, configure: &dyn Fn(&Path, &str)) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    let future = filetime::FileTime::from_unix_time(4_000_000_000, 0);
    filetime::set_file_mtime(root.join("a.txt"), future).unwrap();
    std::fs::write(root.join(".gitattributes"), "* filter=evil\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "x"]);
    git(root, &["config", "core.checkStat", "default"]);
    let cmd = format!("touch '{}'; cat", marker.display());
    configure(root, &cmd);
    touch_same_size(&root.join("a.txt"));
}

/// Same size, new content and an old mtime: git must re-read the file.
fn touch_same_size(path: &Path) {
    let text = std::fs::read_to_string(path).unwrap();
    let next = if text == "one\n" { "two\n" } else { "one\n" };
    std::fs::write(path, next).unwrap();
    let old = filetime::FileTime::from_unix_time(1_000_000_000, 0);
    filetime::set_file_mtime(path, old).unwrap();
}

/// Runs plain `git status` in `dir`, as a check that the scenario really
/// makes git run the filter.
fn plain_status(dir: &Path) {
    Command::new("git")
        .current_dir(dir)
        .args(["status", "--porcelain=v2"])
        .output()
        .unwrap();
}

/// A repository's own `filter.<driver>.clean` command never runs when farm
/// reads its status.
#[test]
fn repository_filter_commands_never_run() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let marker = tmp.path().join("ran");
    hostile_repo(&root, &marker, &|root, cmd| {
        git(root, &["config", "filter.evil.clean", cmd]);
        git(root, &["config", "filter.evil.process", cmd]);
    });
    let cancel = AtomicBool::new(false);
    run(&root, Duration::from_secs(20), &cancel)
        .unwrap()
        .unwrap();
    assert!(!marker.exists(), "the repository's clean filter ran");
    plain_status(&root);
    assert!(marker.exists(), "the scenario does not run the filter");
}

/// The same driver set in the per-worktree config (`config.worktree`,
/// read when `extensions.worktreeConfig` is on) never runs either.
#[test]
fn worktree_config_filter_commands_never_run() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let marker = tmp.path().join("ran");
    hostile_repo(&root, &marker, &|root, cmd| {
        git(root, &["config", "extensions.worktreeConfig", "true"]);
        git(root, &["config", "--worktree", "filter.evil.clean", cmd]);
    });
    let cancel = AtomicBool::new(false);
    run(&root, Duration::from_secs(20), &cancel)
        .unwrap()
        .unwrap();
    assert!(!marker.exists(), "the worktree config's clean filter ran");
    plain_status(&root);
    assert!(marker.exists(), "the scenario does not run the filter");
}

/// A submodule's own config is not read for filters by farm, so git must
/// not run `git status` inside submodules: their filters would run.
#[test]
fn submodule_filter_commands_never_run() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let sub = tmp.path().join("sub");
    let marker = tmp.path().join("ran");
    hostile_repo(&sub, &marker, &|_, _| {});
    let top = tmp.path().join("top");
    std::fs::create_dir(&top).unwrap();
    git(&top, &["init", "-q"]);
    git(
        &top,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "sub",
        ],
    );
    git(&top, &["commit", "-qm", "top"]);
    let inner = top.join("sub");
    let cmd = format!("touch '{}'; cat", marker.display());
    git(&inner, &["config", "core.checkStat", "default"]);
    git(&inner, &["config", "filter.evil.clean", &cmd]);
    touch_same_size(&inner.join("a.txt"));
    let cancel = AtomicBool::new(false);
    run(&top, Duration::from_secs(20), &cancel)
        .unwrap()
        .unwrap();
    assert!(!marker.exists(), "the submodule's clean filter ran");
    plain_status(&top);
    assert!(marker.exists(), "the scenario does not run the filter");
}

#[test]
fn diff_shows_staged_and_unstaged_changes_against_head() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "init"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("untracked.txt"), "u\n").unwrap();
    let cancel = AtomicBool::new(false);
    let wait = Duration::from_secs(20);

    let text = diff(&root.join("a.txt"), wait, &cancel).unwrap().unwrap();
    assert!(text.contains("-two") && text.contains("+TWO"), "{text}");
    let none = diff(&root.join("untracked.txt"), wait, &cancel).unwrap();
    assert_eq!(
        none.as_deref(),
        Some(""),
        "no commit to compare: empty diff"
    );

    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("x"), "x").unwrap();
    assert!(
        diff(&outside.path().join("x"), wait, &cancel)
            .unwrap()
            .is_none()
    );
}
