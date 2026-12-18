//! Extraction and archive creation as jobs: every format, conflicts,
//! cancellation, hostile archives (zip-slip, link escapes, bombs) and
//! round trips.

mod jobs_common;
mod vfs_common;

use farm_core::jobs::{
    ConflictAnswer, ConflictPolicy, ConflictResolution, ErrorAnswer, JobEvent, JobManager, JobSpec,
    PackFormat, Phase,
};
use farm_core::vfs::{Compression, Limits, Location, VPath, Vfs};
use jobs_common::{expect_error, finish, next_notable, run_ok};
use std::fs;
use std::path::{Path, PathBuf};
use vfs_common::*;

fn at(path: &Path, inner: &str) -> Location {
    Location::Archive {
        archive: Box::new(Location::Local(path.to_path_buf())),
        inner: VPath::parse(inner).unwrap(),
    }
}

fn extract(vfs: &Vfs, sources: Vec<Location>, dest: &Path) -> JobSpec {
    JobSpec::Extract {
        vfs: vfs.clone(),
        sources,
        dest: dest.to_path_buf(),
    }
}

/// Names of everything under `dir`, relative, sorted; folders end in `/`.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let rel = e
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                out.push(format!("{rel}/"));
                stack.push(e.path());
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

fn no_part_files(dir: &Path) {
    for name in tree(dir) {
        assert!(
            !name.contains(".farm-part-"),
            "leftover temporary file {name}"
        );
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "extract asks questions on Windows; Windows gap, see PLAN.md"
)]
fn extracts_every_format_with_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    let mut archives: Vec<PathBuf> = TARS
        .iter()
        .map(|(c, n)| write(tmp.path(), n, &compress(&tar(&sample()), *c)))
        .collect();
    archives.push(write(tmp.path(), "t.zip", &zip(&sample())));
    for archive in archives {
        let dest = tmp.path().join(format!(
            "out-{}",
            archive.file_name().unwrap().to_string_lossy()
        ));
        let report = run_ok(
            extract(&vfs, vec![at(&archive, "")], &dest),
            ConflictPolicy::Ask,
        );
        assert!(report.errors.is_empty(), "{archive:?}: {:?}", report.errors);
        assert_eq!(
            tree(&dest),
            [
                "docs/",
                "docs/deep/",
                "docs/deep/inner.txt",
                "docs/link",
                "docs/readme.txt",
                "top.txt"
            ],
            "{archive:?}"
        );
        assert_eq!(
            fs::read_to_string(dest.join("docs/deep/inner.txt")).unwrap(),
            "deep data"
        );
        assert_eq!(
            fs::read_link(dest.join("docs/link")).unwrap(),
            Path::new("readme.txt")
        );
        let meta = fs::metadata(dest.join("top.txt")).unwrap();
        let mtime = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        assert_eq!(mtime.as_secs(), MTIME, "{archive:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(meta.permissions().mode() & 0o777, 0o640);
        }
        assert_eq!(report.files_done, 4);
        no_part_files(&dest);
    }
}

#[test]
fn a_single_file_can_be_extracted_under_a_new_name() {
    let tmp = tempfile::tempdir().unwrap();
    let a = write(
        tmp.path(),
        "t.tar.zst",
        &compress(&tar(&sample()), Compression::Zstd),
    );
    let dest = tmp.path().join("renamed.txt");
    let report = run_ok(
        extract(&Vfs::default(), vec![at(&a, "docs/readme.txt")], &dest),
        ConflictPolicy::Ask,
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(fs::read_to_string(dest).unwrap(), "hello archive");
}

#[test]
#[cfg_attr(
    windows,
    ignore = "extract asks questions on Windows; Windows gap, see PLAN.md"
)]
fn conflicts_follow_the_policy_and_answers() {
    let tmp = tempfile::tempdir().unwrap();
    let a = write(tmp.path(), "t.zip", &zip(&sample()));
    let dest = tmp.path().join("out");
    fs::create_dir_all(dest.join("docs")).unwrap();
    fs::write(dest.join("docs/readme.txt"), "mine").unwrap();
    fs::write(dest.join("top.txt"), "mine too").unwrap();
    let vfs = Vfs::default();
    let sources = vec![at(&a, "docs"), at(&a, "top.txt")];

    let report = run_ok(extract(&vfs, sources.clone(), &dest), ConflictPolicy::Skip);
    assert_eq!(report.skipped, 2);
    assert_eq!(
        fs::read_to_string(dest.join("docs/readme.txt")).unwrap(),
        "mine"
    );
    assert_eq!(
        fs::read_to_string(dest.join("docs/deep/inner.txt")).unwrap(),
        "deep data"
    );

    let report = run_ok(
        extract(&vfs, sources.clone(), &dest),
        ConflictPolicy::RenameNew,
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        fs::read_to_string(dest.join("top (1).txt")).unwrap(),
        "top level"
    );
    assert_eq!(
        fs::read_to_string(dest.join("top.txt")).unwrap(),
        "mine too"
    );

    let mut m = JobManager::new();
    let id = m.submit(extract(&vfs, sources, &dest), ConflictPolicy::Ask);
    let mut asked = 0;
    let report = loop {
        match next_notable(&m, id) {
            JobEvent::Conflict { src, dest: d, .. } => {
                asked += 1;
                assert!(src.to_string_lossy().contains("t.zip"), "{src:?}");
                assert!(d.starts_with(tmp.path().join("out")));
                m.answer_conflict(
                    id,
                    ConflictResolution {
                        answer: ConflictAnswer::Overwrite,
                        apply_to_all: false,
                    },
                );
            }
            JobEvent::Finished { report, .. } => break report,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(asked >= 3, "asked {asked}");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        fs::read_to_string(dest.join("top.txt")).unwrap(),
        "top level"
    );
    no_part_files(&dest);
}

#[test]
fn cancelling_at_a_conflict_leaves_no_partial_files() {
    let tmp = tempfile::tempdir().unwrap();
    let big = vec![7u8; 3 << 20];
    let a = write(
        tmp.path(),
        "t.tar.gz",
        &compress(
            &tar(&[
                File("a.bin", big.clone()),
                File("b.bin", big.clone()),
                File("c.bin", big),
            ]),
            Compression::Gzip,
        ),
    );
    let dest = tmp.path().join("out");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("b.bin"), "old").unwrap();
    let mut m = JobManager::new();
    let id = m.submit(
        extract(&Vfs::default(), vec![at(&a, "")], &dest),
        ConflictPolicy::Ask,
    );
    match next_notable(&m, id) {
        JobEvent::Conflict { .. } => m.cancel(id),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let report = finish(&m, id);
    assert!(report.cancelled);
    assert_eq!(tree(&dest), ["a.bin", "b.bin"]);
    assert_eq!(fs::read(dest.join("a.bin")).unwrap().len(), 3 << 20);
    assert_eq!(fs::read_to_string(dest.join("b.bin")).unwrap(), "old");
}

#[test]
fn cancelling_mid_file_leaves_no_partial_file() {
    let tmp = tempfile::tempdir().unwrap();
    let big = vec![1u8; 48 << 20];
    let a = write(tmp.path(), "t.tar", &tar(&[File("big.bin", big)]));
    let dest = tmp.path().join("out");
    let mut m = JobManager::new();
    let id = m.submit(
        extract(&Vfs::default(), vec![at(&a, "")], &dest),
        ConflictPolicy::Ask,
    );
    loop {
        match m.wait_event(jobs_common::TIMEOUT).expect("event") {
            JobEvent::Progress { progress, .. } if progress.phase == Phase::Running => {
                m.cancel(id);
                break;
            }
            JobEvent::Finished { .. } => break,
            _ => {}
        }
    }
    let report = loop {
        if let JobEvent::Finished { report, .. } = m.wait_event(jobs_common::TIMEOUT).expect("end")
        {
            break report;
        }
    };
    let left = tree(&dest);
    if report.cancelled {
        assert!(left.is_empty() || left == ["big.bin"], "{left:?}");
    }
    if left == ["big.bin"] {
        assert_eq!(fs::metadata(dest.join("big.bin")).unwrap().len(), 48 << 20);
    }
    no_part_files(&dest);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "extract asks questions on Windows; Windows gap, see PLAN.md"
)]
fn hostile_archives_write_nothing_outside_the_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("base");
    fs::create_dir_all(&base).unwrap();
    let members = vec![
        file("../escape.txt", "x"),
        file("/tmp/abs-farm-test.txt", "x"),
        file("a/../../up.txt", "x"),
        Link("out", "/etc"),
        file("out/passwd", "x"),
        Link("rel", "../../outside"),
        Link("fine", "sub/ok.txt"),
        file("sub/ok.txt", "ok"),
    ];
    let a = write(&base, "h.tar", &tar(&members));
    let dest = base.join("dest");
    let report = run_ok(
        extract(&Vfs::default(), vec![at(&a, "")], &dest),
        ConflictPolicy::Ask,
    );
    assert_eq!(
        tree(&base),
        [
            "dest/",
            "dest/fine",
            "dest/sub/",
            "dest/sub/ok.txt",
            "h.tar"
        ]
    );
    assert!(!tmp.path().join("escape.txt").exists());
    assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
    assert!(
        report
            .errors
            .iter()
            .all(|(_, m)| m.contains("outside the destination")),
        "{:?}",
        report.errors
    );
    assert_eq!(
        fs::read_link(dest.join("fine")).unwrap(),
        Path::new("sub/ok.txt")
    );
}

#[cfg(unix)]
#[test]
fn never_writes_through_a_link_in_the_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let a = write(tmp.path(), "t.zip", &zip(&sample()));
    let dest = tmp.path().join("dest");
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&dest).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dest.join("docs")).unwrap();
    let mut m = JobManager::new();
    let id = m.submit(
        extract(&Vfs::default(), vec![at(&a, "")], &dest),
        ConflictPolicy::Ask,
    );
    let mut errors = 0;
    let report = loop {
        match next_notable(&m, id) {
            JobEvent::Error { message, .. } => {
                errors += 1;
                assert!(message.contains("symbolic link"), "{message}");
                m.answer_error(id, ErrorAnswer::Skip);
            }
            JobEvent::Finished { report, .. } => break report,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(errors >= 1);
    assert_eq!(report.errors.len(), errors);
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    assert_eq!(
        fs::read_to_string(dest.join("top.txt")).unwrap(),
        "top level"
    );
}

#[test]
fn bombs_stop_the_job_with_a_clear_error_and_leave_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let zeros = vec![0u8; 8 << 20];
    let z = write(
        tmp.path(),
        "bomb.zip",
        &zip(&[File("a", zeros.clone()), File("b", zeros.clone())]),
    );
    // The declared total is over the limit: refused before any work.
    let small = Vfs::new(Limits {
        max_total: 1 << 20,
        ..Limits::default()
    });
    let dest = tmp.path().join("d1");
    let report = run_ok(
        extract(&small, vec![at(&z, "")], &dest),
        ConflictPolicy::Ask,
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(
        report.errors[0].1.contains("archive bomb"),
        "{:?}",
        report.errors
    );
    assert!(!dest.exists() || tree(&dest).is_empty());
    // The data expands past the ratio while it is written.
    let ratio = Vfs::new(Limits {
        max_ratio: 20,
        ratio_grace: 1 << 20,
        ..Limits::default()
    });
    let dest = tmp.path().join("d2");
    let report = run_ok(
        extract(&ratio, vec![at(&z, "")], &dest),
        ConflictPolicy::Ask,
    );
    assert!(report.cancelled, "the job stops");
    assert!(
        report
            .errors
            .iter()
            .any(|(_, m)| m.contains("archive bomb")),
        "{:?}",
        report.errors
    );
    assert!(tree(&dest).is_empty(), "{:?}", tree(&dest));
}

#[test]
fn encrypted_entries_are_reported_and_skippable() {
    let tmp = tempfile::tempdir().unwrap();
    let z = write(
        tmp.path(),
        "enc.zip",
        &raw_zip(&[
            (b"secret.txt", b"xxxxxxxxxxxx", 1),
            (b"plain.txt", b"ok", 0),
        ]),
    );
    let dest = tmp.path().join("out");
    let mut m = JobManager::new();
    let id = m.submit(
        extract(&Vfs::default(), vec![at(&z, "")], &dest),
        ConflictPolicy::Ask,
    );
    let (_, message) = expect_error(&m, id, ErrorAnswer::Skip);
    assert!(message.contains("encrypted"), "{message}");
    let report = finish(&m, id);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(tree(&dest), ["plain.txt"]);
}

fn source_tree(dir: &Path) -> Vec<PathBuf> {
    fs::create_dir_all(dir.join("proj/src")).unwrap();
    fs::create_dir_all(dir.join("proj/empty")).unwrap();
    fs::write(dir.join("proj/src/main.rs"), "fn main() {}").unwrap();
    fs::write(dir.join("proj/README"), vec![b'r'; 200_000]).unwrap();
    fs::write(dir.join("loose.txt"), "loose").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("src/main.rs", dir.join("proj/link")).unwrap();
    vec![dir.join("proj"), dir.join("loose.txt")]
}

#[test]
fn created_archives_round_trip_in_every_format() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let sources = source_tree(&src);
    let vfs = Vfs::default();
    for format in PackFormat::ALL {
        let archive = tmp.path().join(format!("out{}", format.suffix()));
        let report = run_ok(
            JobSpec::Pack {
                sources: sources.clone(),
                dest: archive.clone(),
                format,
            },
            ConflictPolicy::Ask,
        );
        assert!(report.errors.is_empty(), "{format:?}: {:?}", report.errors);
        assert!(!report.cancelled);
        assert_eq!(
            PackFormat::from_name(&archive.to_string_lossy()),
            Some(format)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&archive).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o644);
        }
        let dest = tmp.path().join(format!("back-{format:?}"));
        let report = run_ok(
            extract(&vfs, vec![at(&archive, "")], &dest),
            ConflictPolicy::Ask,
        );
        assert!(report.errors.is_empty(), "{format:?}: {:?}", report.errors);
        assert_eq!(tree(&dest), tree(&src), "{format:?}");
        assert_eq!(
            fs::read(dest.join("proj/README")).unwrap(),
            fs::read(src.join("proj/README")).unwrap()
        );
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(dest.join("proj/link")).unwrap(),
            Path::new("src/main.rs")
        );
        no_part_files(tmp.path());
    }
}

#[test]
fn creation_never_replaces_and_never_archives_into_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let sources = source_tree(&src);
    let existing = tmp.path().join("there.zip");
    fs::write(&existing, "keep me").unwrap();
    let report = run_ok(
        JobSpec::Pack {
            sources: sources.clone(),
            dest: existing.clone(),
            format: PackFormat::Zip,
        },
        ConflictPolicy::Overwrite,
    );
    assert_eq!(report.errors.len(), 1);
    assert_eq!(fs::read_to_string(&existing).unwrap(), "keep me");
    let inside = src.join("proj/self.tar.gz");
    let report = run_ok(
        JobSpec::Pack {
            sources,
            dest: inside.clone(),
            format: PackFormat::TarGz,
        },
        ConflictPolicy::Ask,
    );
    assert_eq!(report.errors.len(), 1);
    assert!(!inside.exists());
    no_part_files(tmp.path());
}

#[test]
fn describe_names_extract_and_pack_jobs() {
    let vfs = Vfs::default();
    let spec = extract(
        &vfs,
        vec![at(Path::new("/x/a.zip"), "f.txt")],
        Path::new("/d"),
    );
    assert_eq!(farm_core::jobs::describe(&spec), "Extract f.txt → /d");
    let spec = JobSpec::Pack {
        sources: vec![PathBuf::from("/x/a"), PathBuf::from("/x/b")],
        dest: PathBuf::from("/d/o.zip"),
        format: PackFormat::Zip,
    };
    assert_eq!(
        farm_core::jobs::describe(&spec),
        "Archive 2 items → /d/o.zip"
    );
}
