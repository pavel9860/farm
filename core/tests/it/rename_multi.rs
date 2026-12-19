//! Multi-rename planning, application and editor round trip.

use farm_core::rename::{
    CaseChange, Date, EditError, ProblemKind, RenamePlan, RenameRule, RenameSource, apply,
    names_to_text, parse_edited, plan, plan_names, plan_with, rename_all,
};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn src(path: &str) -> RenameSource {
    RenameSource {
        path: PathBuf::from(path),
        is_dir: false,
        date: Some(Date {
            year: 2026,
            month: 3,
            day: 7,
        }),
    }
}

fn rule(template: &str) -> RenameRule {
    RenameRule {
        template: template.into(),
        ..RenameRule::default()
    }
}

fn nothing_exists(_: &RenameSource, _: &Path) -> bool {
    false
}

fn names(plan: &RenamePlan) -> Vec<String> {
    plan.items
        .iter()
        .map(|(_, n)| n.to_string_lossy().into_owned())
        .collect()
}

fn new_names(sources: &[RenameSource], rule: &RenameRule) -> Vec<String> {
    names(&plan_with(sources, rule, &nothing_exists))
}

fn kinds(plan: &RenamePlan, index: usize) -> Vec<ProblemKind> {
    plan.problems
        .iter()
        .filter(|p| p.index == Some(index))
        .map(|p| p.kind.clone())
        .collect()
}

#[test]
fn placeholders_expand() {
    let sources = [src("/d/photos/holiday.jpeg"), src("/d/photos/beach.png")];
    assert_eq!(
        new_names(&sources, &rule("[N]_[C:3].[E]")),
        ["holiday_001.jpeg", "beach_002.png"]
    );
    assert_eq!(
        new_names(&sources, &rule("[P]-[Y][M][D]-[C].[E]")),
        ["photos-20260307-1.jpeg", "photos-20260307-2.png"]
    );
    assert_eq!(
        new_names(&sources, &rule("[N2-4]|[N1]|[N3-]")),
        ["oli|h|liday", "eac|b|ach"]
    );
    assert_eq!(
        new_names(&sources, &rule("x[N10-12].[E]")),
        ["x.jpeg", "x.png"],
        "ranges past the end of the name are empty"
    );
}

#[test]
fn extension_rules() {
    let mut dir = src("/d/my.folder");
    dir.is_dir = true;
    let sources = [
        src("/d/README"),
        src("/d/.bashrc"),
        src("/d/archive.tar.gz"),
        src("/d/trailing."),
        dir,
    ];
    let r = RenameRule::default();
    assert_eq!(
        new_names(&sources, &r),
        [
            "README",
            ".bashrc",
            "archive.tar.gz",
            "trailing.",
            "my.folder"
        ],
        "the default template is the identity"
    );
    assert_eq!(
        new_names(&sources, &rule("<[N]>[E]")),
        [
            "<README>",
            "<.bashrc>",
            "<archive.tar>gz",
            "<trailing.>",
            "<my.folder>"
        ]
    );
    let plan = plan_with(&sources, &r, &nothing_exists);
    assert!(!plan.is_blocked());
    assert_eq!(plan.changes().count(), 0);
    assert!((0..5).all(|i| kinds(&plan, i) == [ProblemKind::Unchanged]));
}

#[test]
fn literal_text_and_unknown_placeholders_are_kept() {
    let sources = [src("/d/a.txt")];
    assert_eq!(
        new_names(&sources, &rule("[[X] [N] [C:x]")),
        ["[[X] a [C:x]"]
    );
}

#[test]
fn counters_start_and_step() {
    let sources = [src("/d/a"), src("/d/b"), src("/d/c")];
    let r = RenameRule {
        counter_start: 8,
        counter_step: 5,
        ..rule("[C:2]")
    };
    assert_eq!(new_names(&sources, &r), ["08", "13", "18"]);
    let r = RenameRule {
        counter_start: u64::MAX - 1,
        counter_step: 2,
        ..rule("[C]")
    };
    let out = new_names(&sources, &r);
    assert_eq!(out[1], u64::MAX.to_string(), "the counter saturates");
}

#[test]
fn search_and_replace_after_the_template() {
    let sources = [src("/d/IMG_0042.JPG"), src("/d/img_0043.jpg")];
    let r = RenameRule {
        search: "img_".into(),
        replace: "photo-".into(),
        ..RenameRule::default()
    };
    assert_eq!(
        new_names(&sources, &r),
        ["photo-0042.JPG", "photo-0043.jpg"]
    );
    let r = RenameRule {
        case_sensitive: true,
        ..r
    };
    assert_eq!(new_names(&sources, &r), ["IMG_0042.JPG", "photo-0043.jpg"]);
    let r = RenameRule {
        search: "$1.".into(),
        replace: "$2".into(),
        ..rule("$1.[N]")
    };
    assert_eq!(
        new_names(&sources[..1], &r),
        ["$2IMG_0042"],
        "plain mode is literal on both sides"
    );
}

#[test]
fn regex_captures() {
    let sources = [src("/d/2024-05-01 report.pdf"), src("/d/notes.txt")];
    let r = RenameRule {
        search: r"^(\d{4})-(\d\d)-(\d\d) (.*)$".into(),
        replace: "${4} ($3.$2.$1)".into(),
        regex: true,
        ..rule("[N]")
    };
    assert_eq!(new_names(&sources, &r), ["report (01.05.2024)", "notes"]);
    let r = RenameRule {
        search: "(".into(),
        ..r
    };
    let plan = plan_with(&sources, &r, &nothing_exists);
    assert!(plan.is_blocked());
    assert!(matches!(
        plan.problems.as_slice(),
        [p] if p.index.is_none() && matches!(p.kind, ProblemKind::BadPattern(_))
    ));
    assert_eq!(names(&plan), ["2024-05-01 report.pdf", "notes.txt"]);
}

#[test]
fn case_changes_apply_last() {
    let sources = [src("/d/hello wORLD.Txt")];
    let with = |case| RenameRule {
        case,
        search: "world".into(),
        replace: "there-you".into(),
        ..RenameRule::default()
    };
    assert_eq!(
        new_names(&sources, &with(CaseChange::Lower)),
        ["hello there-you.txt"]
    );
    assert_eq!(
        new_names(&sources, &with(CaseChange::Upper)),
        ["HELLO THERE-YOU.TXT"]
    );
    assert_eq!(
        new_names(&sources, &with(CaseChange::Title)),
        ["Hello There-You.Txt"]
    );
    assert_eq!(
        new_names(&sources, &with(CaseChange::Keep)),
        ["hello there-you.Txt"]
    );
}

#[test]
fn invalid_names_are_problems() {
    let sources = [
        src("/d/a"),
        src("/d/b"),
        src("/d/c"),
        src("/d/e"),
        src("/d/f"),
    ];
    let edited = ["", "..", "x/y", &"n".repeat(256), "."].map(OsString::from);
    let plan = plan_names(&sources, edited.to_vec(), &nothing_exists);
    assert_eq!(kinds(&plan, 0), [ProblemKind::Empty]);
    assert_eq!(kinds(&plan, 1), [ProblemKind::Reserved]);
    assert_eq!(kinds(&plan, 2), [ProblemKind::BadCharacter]);
    assert_eq!(kinds(&plan, 3), [ProblemKind::TooLong]);
    assert_eq!(kinds(&plan, 4), [ProblemKind::Reserved]);
    assert!(plan.is_blocked());
    assert_eq!(plan.blocking_count(), 5);
}

#[test]
fn duplicates_within_the_batch() {
    let sources = [src("/d/a.txt"), src("/d/b.txt"), src("/e/c.txt")];
    let plan = plan_with(&sources, &rule("same"), &nothing_exists);
    assert_eq!(kinds(&plan, 0), [ProblemKind::Duplicate(1)]);
    assert_eq!(kinds(&plan, 1), [ProblemKind::Duplicate(0)]);
    assert!(
        kinds(&plan, 2).is_empty(),
        "another directory does not collide"
    );
    // Renaming onto an item that keeps its name is a duplicate too.
    let plan = plan_names(
        &sources[..2],
        vec!["b.txt".into(), "b.txt".into()],
        &nothing_exists,
    );
    assert_eq!(kinds(&plan, 1), [ProblemKind::Duplicate(0)]);
    assert!(plan.is_blocked());
}

#[test]
fn collisions_with_entries_outside_the_batch() {
    let sources = [src("/d/a"), src("/d/b")];
    let taken = |_: &RenameSource, target: &Path| target == Path::new("/d/z");
    let plan = plan_names(&sources, vec!["z".into(), "c".into()], &taken);
    assert_eq!(kinds(&plan, 0), [ProblemKind::Exists]);
    assert!(kinds(&plan, 1).is_empty());
    // A target that is itself renamed away in the batch is free.
    let all_taken = |_: &RenameSource, _: &Path| true;
    let swap = plan_names(&sources, vec!["b".into(), "a".into()], &all_taken);
    assert!(!swap.is_blocked(), "{:?}", swap.problems);
}

#[test]
fn plan_checks_the_disk() {
    let tmp = TempDir::new().unwrap();
    for n in ["a", "b", "outside"] {
        fs::write(tmp.path().join(n), n).unwrap();
    }
    let sources = [
        RenameSource::from_path(&tmp.path().join("a")).unwrap(),
        RenameSource::from_path(&tmp.path().join("b")).unwrap(),
    ];
    let p = plan(
        &sources,
        &RenameRule {
            search: "a".into(),
            replace: "outside".into(),
            ..RenameRule::default()
        },
    );
    assert_eq!(kinds(&p, 0), [ProblemKind::Exists]);
    assert_eq!(kinds(&p, 1), [ProblemKind::Unchanged]);
}

fn files(dir: &Path, names: &[&str]) {
    for n in names {
        fs::write(dir.join(n), format!("content of {n}")).unwrap();
    }
}

fn content(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn pairs(dir: &Path, list: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> {
    list.iter()
        .map(|(a, b)| (dir.join(a), dir.join(b)))
        .collect()
}

#[test]
fn apply_handles_swaps_chains_and_cycles() {
    let tmp = TempDir::new().unwrap();
    let d = tmp.path();
    files(d, &["a", "b", "c", "x", "y", "p", "q", "r"]);
    let list = [
        ("a", "b"),
        ("b", "a"),
        ("x", "y"),
        ("y", "z"),
        ("p", "q"),
        ("q", "r"),
        ("r", "p"),
        ("c", "c"),
    ];
    let done = rename_all(&pairs(d, &list)).unwrap();
    assert_eq!(listing(d), ["a", "b", "c", "p", "q", "r", "y", "z"]);
    assert_eq!(content(d, "b"), "content of a");
    assert_eq!(content(d, "a"), "content of b");
    assert_eq!(content(d, "y"), "content of x");
    assert_eq!(content(d, "z"), "content of y");
    assert_eq!(content(d, "q"), "content of p");
    assert_eq!(content(d, "r"), "content of q");
    assert_eq!(content(d, "p"), "content of r");
    let mut net: Vec<_> = done
        .iter()
        .map(|(a, b)| {
            let n = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
            (n(a), n(b))
        })
        .collect();
    net.sort();
    let mut want: Vec<_> = list[..7]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    want.sort();
    assert_eq!(
        net, want,
        "only net renames are reported, no temporary names"
    );
    // Undo: the reported pairs reversed restore every name.
    let undo: Vec<_> = done.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
    rename_all(&undo).unwrap();
    for n in ["a", "b", "c", "x", "y", "p", "q", "r"] {
        assert_eq!(content(d, n), format!("content of {n}"));
    }
}

#[test]
fn apply_rolls_back_on_failure() {
    let tmp = TempDir::new().unwrap();
    let d = tmp.path();
    files(d, &["a", "b", "c", "m"]);
    let sources: Vec<_> = ["a", "b", "m", "c"]
        .iter()
        .map(|n| RenameSource::from_path(&d.join(n)).unwrap())
        .collect();
    let plan = plan_names(
        &sources,
        ["b", "a", "n", "d"].map(OsString::from).to_vec(),
        &nothing_exists,
    );
    assert!(!plan.is_blocked());
    // Someone creates the last target after planning.
    fs::write(d.join("d"), "intruder").unwrap();
    let err = apply(&plan).unwrap_err();
    assert_eq!(err.path, d.join("c"));
    assert_eq!(err.error.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(err.rolled_back(), "{:?}", err.rollback_errors);
    assert_eq!(listing(d), ["a", "b", "c", "d", "m"]);
    for n in ["a", "b", "c", "m"] {
        assert_eq!(content(d, n), format!("content of {n}"));
    }
    assert_eq!(content(d, "d"), "intruder");
}

#[test]
fn apply_refuses_blocked_plans_and_cross_directory_pairs() {
    let tmp = TempDir::new().unwrap();
    let d = tmp.path();
    files(d, &["a", "b"]);
    let sources = [
        RenameSource::from_path(&d.join("a")).unwrap(),
        RenameSource::from_path(&d.join("b")).unwrap(),
    ];
    let blocked = plan(&sources, &rule("same"));
    assert!(apply(&blocked).is_err());
    let sub = d.join("sub");
    fs::create_dir(&sub).unwrap();
    assert!(rename_all(&[(d.join("a"), sub.join("a"))]).is_err());
    assert_eq!(listing(d), ["a", "b", "sub"]);
}

#[test]
fn editor_round_trip() {
    let names = ["one.txt", "two words.md", "three"].map(OsString::from);
    let text = names_to_text(names.iter().map(OsString::as_os_str)).unwrap();
    assert_eq!(text, b"one.txt\ntwo words.md\nthree\n");
    let edited = b"\xEF\xBB\xBF1.txt\r\n\n   \ntwo words.md\n3\n\n";
    let parsed = parse_edited(edited, 3).unwrap();
    assert_eq!(parsed, ["1.txt", "two words.md", "3"].map(OsString::from));
    // Unchanged lines become non-blocking no-ops in the plan.
    let sources = [src("/d/one.txt"), src("/d/two words.md"), src("/d/three")];
    let plan = plan_names(&sources, parsed, &nothing_exists);
    assert!(!plan.is_blocked());
    assert_eq!(plan.changes().count(), 2);
    assert_eq!(kinds(&plan, 1), [ProblemKind::Unchanged]);
}

#[test]
fn editor_line_count_must_match() {
    assert_eq!(
        parse_edited(b"a\nb\n", 3),
        Err(EditError::LineCount {
            expected: 3,
            found: 2
        })
    );
    assert_eq!(
        parse_edited(b"a\nb\nc\nd", 3),
        Err(EditError::LineCount {
            expected: 3,
            found: 4
        })
    );
    let bad = [OsString::from("ok"), OsString::from("line\nbreak")];
    assert!(matches!(
        names_to_text(bad.iter().map(OsString::as_os_str)),
        Err(EditError::LineBreakInName(_))
    ));
}

#[cfg(unix)]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_unicode_names_survive() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let raw = OsStr::from_bytes(b"caf\xE9.txt");
    let text = names_to_text([raw]).unwrap();
    assert_eq!(parse_edited(&text, 1).unwrap(), [raw.to_os_string()]);
    let source = RenameSource {
        path: Path::new("/d").join(raw),
        is_dir: false,
        date: None,
    };
    let plan = plan_with(&[source], &rule("[N]-x.[E]"), &nothing_exists);
    assert!(!plan.is_blocked());
    assert_eq!(kinds(&plan, 0), [ProblemKind::NotUnicode]);
    assert_eq!(plan.changes().count(), 0);
}
