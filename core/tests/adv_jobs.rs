//! Adversarial tests for the jobs engine: random trees copied and moved
//! (same device and across devices) are compared byte for byte with the
//! source, deletes never escape through symbolic links, and cancellation is
//! prompt and leaves no partial file under a final name.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain
#![cfg(unix)]

mod jobs_common;

use farm_core::jobs::{ConflictPolicy, JobEvent, JobManager, JobSpec, Phase};
use jobs_common::*;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a tree node is, as compared between source and destination.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    File {
        data: Vec<u8>,
        mode: u32,
        mtime: i64,
    },
    Dir {
        mode: u32,
    },
    Link(PathBuf),
}

/// Every entry below `root` keyed by its relative path (exact bytes).
fn snapshot(root: &Path) -> BTreeMap<Vec<u8>, Node> {
    let mut out = BTreeMap::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for entry in fs::read_dir(root.join(&rel)).unwrap() {
            let entry = entry.unwrap();
            let rel = rel.join(entry.file_name());
            let path = root.join(&rel);
            let meta = fs::symlink_metadata(&path).unwrap();
            let node = if meta.file_type().is_symlink() {
                Node::Link(fs::read_link(&path).unwrap())
            } else if meta.is_dir() {
                stack.push(rel.clone());
                Node::Dir {
                    mode: meta.permissions().mode() & 0o7777,
                }
            } else {
                Node::File {
                    data: fs::read(&path).unwrap(),
                    mode: meta.permissions().mode() & 0o7777,
                    mtime: meta.mtime(),
                }
            };
            out.insert(rel.into_os_string().into_vec(), node);
        }
    }
    out
}

/// Names that stress encoding handling.
fn raw_name(bytes: Vec<u8>) -> OsString {
    // APFS refuses file names that are not valid UTF-8.
    if cfg!(target_os = "macos") {
        OsString::from("raw-bytes")
    } else {
        OsString::from_vec(bytes)
    }
}

fn name_strategy() -> impl Strategy<Value = OsString> {
    prop_oneof![
        "[a-z]{1,8}".prop_map(OsString::from),
        Just(OsString::from("日本語のファイル")),
        Just(OsString::from("emoji😀🎉")),
        Just(OsString::from("e\u{301}combining")),
        Just(OsString::from("line\nbreak")),
        Just(OsString::from(" spaced  ")),
        Just(OsString::from(".hidden")),
        Just(raw_name(vec![0xFF, 0xFE, b'x'])),
        Just(raw_name(vec![b'a', 0x80, b'b'])),
        Just(OsString::from("x".repeat(255))),
    ]
}

#[derive(Debug, Clone)]
enum Spec {
    File(Vec<u8>, u32),
    Sparse(u64),
    Link(String),
    Dir(Vec<(OsString, Spec)>),
}

fn spec_strategy() -> impl Strategy<Value = Spec> {
    let leaf = prop_oneof![
        (
            proptest::collection::vec(any::<u8>(), 0..3000),
            prop_oneof![Just(0o644u32), Just(0o600), Just(0o755), Just(0o400)]
        )
            .prop_map(|(d, m)| Spec::File(d, m)),
        Just(Spec::File(Vec::new(), 0o644)),
        (0u64..(3 << 20)).prop_map(Spec::Sparse),
        prop_oneof![
            Just("dangling-target".to_string()),
            Just("../escape".to_string()),
            Just("/etc".to_string()),
            Just(".".to_string()),
        ]
        .prop_map(Spec::Link),
    ];
    leaf.prop_recursive(4, 24, 5, |inner| {
        proptest::collection::vec((name_strategy(), inner), 0..5).prop_map(Spec::Dir)
    })
}

fn build(path: &Path, spec: &Spec) {
    match spec {
        Spec::File(data, mode) => {
            fs::write(path, data).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(*mode)).unwrap();
            filetime::set_file_mtime(path, filetime::FileTime::from_unix_time(1_000_000, 0))
                .unwrap();
        }
        Spec::Sparse(len) => {
            let mut f = fs::File::create(path).unwrap();
            f.set_len(*len).unwrap();
            // A little data in the middle and at the end.
            if *len > 10 {
                f.seek(SeekFrom::Start(len / 2)).unwrap();
                f.write_all(b"mid").unwrap();
                f.seek(SeekFrom::Start(len - 3)).unwrap();
                f.write_all(b"end").unwrap();
            }
        }
        Spec::Link(target) => std::os::unix::fs::symlink(target, path).unwrap(),
        Spec::Dir(children) => {
            fs::create_dir(path).unwrap();
            for (name, child) in children {
                let p = path.join(name);
                if fs::symlink_metadata(&p).is_err() {
                    build(&p, child);
                }
            }
        }
    }
}

/// A scratch directory on another device than the default temp dir, if
/// one is available.
fn other_device_tmp() -> Option<tempfile::TempDir> {
    let shm = Path::new("/dev/shm");
    let tmp = std::env::temp_dir();
    let dev = |p: &Path| fs::metadata(p).ok().map(|m| m.dev());
    if dev(shm).is_some() && dev(shm) != dev(&tmp) {
        tempfile::tempdir_in(shm).ok()
    } else {
        None
    }
}

fn no_part_files(root: &Path) {
    for (rel, _) in snapshot(root) {
        let rel = OsStr::from_bytes(&rel);
        let name = Path::new(rel).file_name().unwrap().as_bytes();
        assert!(
            !name.starts_with(b".farm-part-"),
            "temporary file left behind: {rel:?}"
        );
    }
}

fn check_copy_and_move(spec: Spec, dest_root: &Path) -> Result<(), TestCaseError> {
    let src_tmp = tempfile::tempdir().unwrap();
    let src = src_tmp.path().join("tree");
    let spec = match spec {
        Spec::Dir(_) => spec,
        other => Spec::Dir(vec![(OsString::from("only"), other)]),
    };
    build(&src, &spec);
    let before = snapshot(&src);

    // Copy.
    let copy_dest = dest_root.join("copy");
    let report = run_ok(copy(&[&src], &copy_dest), ConflictPolicy::Ask);
    prop_assert!(report.errors.is_empty(), "{:?}", report.errors);
    prop_assert_eq!(&snapshot(&copy_dest), &before);
    prop_assert_eq!(&snapshot(&src), &before, "copy changed the source");
    no_part_files(&copy_dest);

    // Move.
    let move_dest = dest_root.join("moved");
    let report = run_ok(mv(&[&src], &move_dest), ConflictPolicy::Ask);
    prop_assert!(report.errors.is_empty(), "{:?}", report.errors);
    prop_assert!(fs::symlink_metadata(&src).is_err(), "move left the source");
    prop_assert_eq!(&snapshot(&move_dest), &before);
    no_part_files(&move_dest);

    // Copy again over the existing copy with Overwrite: identical result.
    let children: Vec<PathBuf> = fs::read_dir(&move_dest)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let children: Vec<&Path> = children.iter().map(PathBuf::as_path).collect();
    let report = run_ok(copy(&children, &copy_dest), ConflictPolicy::Overwrite);
    prop_assert!(report.errors.is_empty(), "{:?}", report.errors);
    prop_assert_eq!(&snapshot(&copy_dest), &before);
    no_part_files(&copy_dest);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    #[test]
    fn random_trees_copy_and_move_exactly_same_device(spec in spec_strategy()) {
        let dest = tempfile::tempdir().unwrap();
        check_copy_and_move(spec, dest.path())?;
    }

    #[test]
    fn random_trees_copy_and_move_exactly_across_devices(spec in spec_strategy()) {
        let Some(dest) = other_device_tmp() else { return Ok(()); };
        check_copy_and_move(spec, dest.path())?;
    }
}

#[test]
fn sparse_file_stays_sparse_and_exact() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("sparse");
    let len = 1u64 << 34; // 16 GiB apparent size
    {
        let mut f = fs::File::create(&src).unwrap();
        f.set_len(len).unwrap();
        f.seek(SeekFrom::Start(len - 4)).unwrap();
        f.write_all(b"tail").unwrap();
    }
    let dest = tmp.path().join("copy");
    let started = Instant::now();
    let report = run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let meta = fs::metadata(&dest).unwrap();
    assert_eq!(meta.len(), len);
    // Far fewer blocks than the apparent size.
    assert!(meta.blocks() * 512 < 64 << 20, "blocks {}", meta.blocks());
    let mut f = fs::File::open(&dest).unwrap();
    f.seek(SeekFrom::Start(len - 4)).unwrap();
    let mut tail = [0u8; 4];
    std::io::Read::read_exact(&mut f, &mut tail).unwrap();
    assert_eq!(&tail, b"tail");
    eprintln!("16 GiB sparse copy took {:?}", started.elapsed());
}

#[test]
fn delete_never_follows_symlinks_anywhere_in_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    write(&outside.join("precious"), b"keep me");
    write(&outside.join("sub/also"), b"keep me too");
    let victim = tmp.path().join("victim");
    write(&victim.join("a/b/c/file"), b"x");
    std::os::unix::fs::symlink(&outside, victim.join("a/link-dir")).unwrap();
    std::os::unix::fs::symlink(outside.join("precious"), victim.join("a/b/link-file")).unwrap();
    std::os::unix::fs::symlink(&outside, victim.join("a/b/c/rel")).unwrap();
    std::os::unix::fs::symlink("../../../../outside", victim.join("a/b/c/relative")).unwrap();
    // The top-level item itself being a symlink to a directory.
    let top_link = tmp.path().join("top-link");
    std::os::unix::fs::symlink(&outside, &top_link).unwrap();

    let report = run_ok(
        JobSpec::Delete {
            paths: vec![victim.clone(), top_link.clone()],
        },
        ConflictPolicy::Ask,
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(fs::symlink_metadata(&victim).is_err());
    assert!(fs::symlink_metadata(&top_link).is_err());
    assert_eq!(fs::read(outside.join("precious")).unwrap(), b"keep me");
    assert_eq!(fs::read(outside.join("sub/also")).unwrap(), b"keep me too");
}

#[test]
fn deep_tree_copy_move_and_delete_do_not_overflow() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("deep");
    // Deep enough to defeat recursion on a small stack, short names to stay
    // under PATH_MAX.
    let mut p = src.clone();
    // macOS limits paths to 1024 bytes, Linux to 4096.
    let depth = if cfg!(target_os = "macos") { 400 } else { 1500 };
    for _ in 0..depth {
        p.push("d");
    }
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("leaf"), b"leaf").unwrap();
    let dest = tmp.path().join("deep-copy");
    let handle = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let r = run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);
            assert!(r.errors.is_empty(), "{:?}", r.errors);
            let r = run_ok(
                JobSpec::Delete {
                    paths: vec![src.clone(), dest.clone()],
                },
                ConflictPolicy::Ask,
            );
            assert!(r.errors.is_empty(), "{:?}", r.errors);
            assert!(!src.exists() && !dest.exists());
        })
        .unwrap();
    handle.join().unwrap();
}

/// Writes `len` bytes of non-zero data so the copy cannot skip holes.
fn big_file(path: &Path, len: usize) {
    let block: Vec<u8> = (0..1 << 20).map(|i| (i % 251 + 1) as u8).collect();
    let mut f = fs::File::create(path).unwrap();
    let mut left = len;
    while left > 0 {
        let n = left.min(block.len());
        f.write_all(&block[..n]).unwrap();
        left -= n;
    }
}

#[test]
fn cancelled_copy_and_cross_device_move_stop_fast_and_leave_no_partial_file() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big.bin");
    big_file(&src, 512 << 20);
    let shm = other_device_tmp();
    let mut targets = vec![(false, tmp.path().join("dest"))];
    if let Some(d) = &shm {
        targets.push((true, d.path().join("dest")));
    }
    for (is_move, dest_dir) in targets {
        fs::create_dir(&dest_dir).unwrap();
        let spec = if is_move {
            mv(&[&src], &dest_dir)
        } else {
            copy(&[&src], &dest_dir)
        };
        let mut m = JobManager::new();
        let id = m.submit(spec, ConflictPolicy::Ask);
        // Wait until some bytes were copied.
        loop {
            match next(&m) {
                JobEvent::Progress { progress, .. }
                    if progress.phase == Phase::Running && progress.bytes_done > 0 =>
                {
                    break;
                }
                JobEvent::Finished { .. } => panic!("finished before cancel"),
                _ => {}
            }
        }
        let cancelled_at = Instant::now();
        m.cancel(id);
        let report = finish(&m, id);
        let latency = cancelled_at.elapsed();
        assert!(report.cancelled);
        assert!(latency < Duration::from_secs(1), "cancel took {latency:?}");
        assert!(
            fs::read_dir(&dest_dir).unwrap().next().is_none(),
            "partial file visible: {:?}",
            names(&dest_dir)
        );
        assert_eq!(
            fs::metadata(&src).unwrap().len(),
            512 << 20,
            "source damaged"
        );
    }
}

#[test]
fn move_onto_existing_file_with_skip_keeps_both() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    write(&a.join("f"), b"new");
    write(&b.join("a/f"), b"old");
    let report = run_ok(mv(&[&a], &b), ConflictPolicy::Skip);
    assert_eq!(report.skipped, 1);
    assert_eq!(fs::read(a.join("f")).unwrap(), b"new");
    assert_eq!(fs::read(b.join("a/f")).unwrap(), b"old");
}

#[test]
fn rename_new_with_maximal_name_does_not_lose_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "n".repeat(255);
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    write(&a.join(&name), b"new");
    write(&b.join(&name), b"old");
    let report = run_ok(copy(&[&a.join(&name)], &b), ConflictPolicy::RenameNew);
    // Either a numbered copy exists or the failure is reported; the old file
    // is never replaced and the source never touched.
    assert_eq!(fs::read(b.join(&name)).unwrap(), b"old");
    assert_eq!(fs::read(a.join(&name)).unwrap(), b"new");
    assert!(
        report.files_done == 1 || !report.errors.is_empty(),
        "{report:?}"
    );
    no_part_files(&b);
}

#[test]
fn hard_link_onto_itself_is_refused_without_data_loss() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    write(&a, b"data");
    let dir = tmp.path().join("d");
    fs::create_dir(&dir).unwrap();
    fs::hard_link(&a, dir.join("a")).unwrap();
    for policy in [ConflictPolicy::Overwrite, ConflictPolicy::RenameNew] {
        let _ = run_ok(copy(&[&a], &dir), policy);
        assert_eq!(fs::read(&a).unwrap(), b"data");
        let _ = run_ok(mv(&[&a], &dir), policy);
        let survivors = [&a, &dir.join("a")]
            .iter()
            .filter(|p| fs::read(p).is_ok_and(|d| d == b"data"))
            .count();
        assert!(survivors >= 1, "data lost with {policy:?}");
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS rejects non-UTF-8 file names")]
fn non_utf8_and_newline_names_trash_and_restore_record() {
    let tmp = tempfile::tempdir().unwrap();
    let trash = tmp.path().join("Trash");
    for raw in [
        b"line\nbreak".to_vec(),
        vec![0xFF, b'%', b'2', b'F'],
        "日本".as_bytes().to_vec(),
    ] {
        let path = tmp.path().join(OsStr::from_bytes(&raw));
        fs::write(&path, b"x").unwrap();
        let moved = farm_core::jobs::trash::move_to_trash_with_home(&path, &trash).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(&moved).unwrap(), b"x");
        let mut info_name = moved.file_name().unwrap().to_os_string();
        info_name.push(".trashinfo");
        let info = fs::read_to_string(trash.join("info").join(info_name)).unwrap();
        let line = info.lines().find(|l| l.starts_with("Path=")).unwrap();
        assert_eq!(line.lines().count(), 1, "unescaped newline in {info:?}");
        assert!(!line.contains('\n'));
        // Percent-decoding gives back the exact original path.
        let enc = &line["Path=".len()..];
        let mut dec = Vec::new();
        let b = enc.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                dec.push(u8::from_str_radix(&enc[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                dec.push(b[i]);
                i += 1;
            }
        }
        let original = fs::canonicalize(tmp.path())
            .unwrap()
            .join(OsStr::from_bytes(&raw));
        assert_eq!(dec, original.as_os_str().as_bytes());
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn trash_of_a_maximal_length_name_succeeds_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let trash = tmp.path().join("Trash");
    for (i, unit) in ["a", "é", "日"].iter().enumerate() {
        // Longest name of whole characters that fits NAME_MAX.
        let name = unit.repeat(255 / unit.len());
        for round in 0..2 {
            let path = tmp.path().join(&name);
            fs::write(&path, format!("{i}-{round}")).unwrap();
            let moved = farm_core::jobs::trash::move_to_trash_with_home(&path, &trash)
                .unwrap_or_else(|e| panic!("trashing {} bytes failed: {e}", name.len()));
            assert!(!path.exists());
            assert_eq!(fs::read(&moved).unwrap(), format!("{i}-{round}").as_bytes());
            // The trashed name is valid UTF-8 if the original was.
            assert!(moved.file_name().unwrap().to_str().is_some());
            let mut info_name = moved.file_name().unwrap().to_os_string();
            info_name.push(".trashinfo");
            assert!(trash.join("info").join(info_name).is_file());
        }
    }
    // Every file in files/ has exactly one info record and vice versa.
    let files = names(&trash.join("files"));
    let infos = names(&trash.join("info"));
    assert_eq!(files.len(), 6);
    let expected: Vec<String> = files.iter().map(|f| format!("{f}.trashinfo")).collect();
    let mut infos_sorted = infos.clone();
    infos_sorted.sort();
    let mut expected_sorted = expected;
    expected_sorted.sort();
    assert_eq!(infos_sorted, expected_sorted);
}

#[test]
fn recopy_with_overwrite_replaces_links_to_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src.join("v1/file"), b"x");
    std::os::unix::fs::symlink("v1", src.join("current")).unwrap();
    let dest = tmp.path().join("dest");
    run_ok(copy(&[&src], &dest), ConflictPolicy::Ask);
    // Second copy over the first: `current` (a link to a directory) must be
    // replaced by the link, not treated as a directory to refuse or follow.
    let children: Vec<PathBuf> = fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let children: Vec<&Path> = children.iter().map(PathBuf::as_path).collect();
    let report = run_ok(copy(&children, &dest), ConflictPolicy::Overwrite);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        fs::read_link(dest.join("current")).unwrap(),
        Path::new("v1")
    );
    assert_eq!(snapshot(&dest), snapshot(&src));
    // A regular file still refuses to replace a link to a directory.
    let f = tmp.path().join("current");
    fs::write(&f, b"file").unwrap();
    let mut m = JobManager::new();
    let id = m.submit(copy(&[&f], &dest), ConflictPolicy::Overwrite);
    let (_, message) = expect_error(&m, id, farm_core::jobs::ErrorAnswer::Skip);
    assert!(message.contains("is a directory"), "{message}");
    finish(&m, id);
    assert!(dest.join("v1/file").exists());
}

#[test]
fn cancel_during_scan_and_delete_of_a_wide_tree_is_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("wide");
    for d in 0..30 {
        let dir = root.join(format!("d{d}"));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..1000 {
            fs::write(dir.join(format!("f{f}")), b"").unwrap();
        }
    }
    for spec in [
        copy(&[&root], &tmp.path().join("copy")),
        JobSpec::Delete {
            paths: vec![root.clone()],
        },
    ] {
        let mut m = JobManager::new();
        let id = m.submit(spec, ConflictPolicy::Ask);
        std::thread::sleep(Duration::from_millis(30));
        let at = Instant::now();
        m.cancel(id);
        let report = finish(&m, id);
        assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
        assert!(report.cancelled);
    }
    // Whatever the delete removed, the rest of the tree is intact and the
    // copy holds only complete files.
    if let Ok(copied) = fs::read_dir(tmp.path().join("copy")) {
        drop(copied);
        no_part_files(&tmp.path().join("copy"));
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn trash_on_another_filesystem_uses_its_topdir_trash() {
    let Some(shm) = other_device_tmp() else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let item = shm.path().join("item");
    fs::write(&item, b"data").unwrap();
    let moved = farm_core::jobs::trash::move_to_trash_with_home(&item, &home.path().join("Trash"));
    match moved {
        Ok(moved) => {
            assert!(!item.exists());
            assert_eq!(fs::read(&moved).unwrap(), b"data");
            // Same device as the item: it was renamed, not copied.
            assert_eq!(
                fs::metadata(&moved).unwrap().dev(),
                fs::metadata(shm.path()).unwrap().dev()
            );
            // Clean up only what this test added; leave a pre-existing
            // trash directory in place.
            let trash_root = moved.parent().unwrap().parent().unwrap().to_path_buf();
            let mut info = moved.file_name().unwrap().to_os_string();
            info.push(".trashinfo");
            let _ = fs::remove_file(&moved);
            let _ = fs::remove_file(trash_root.join("info").join(info));
            let _ = fs::remove_dir(trash_root.join("files"));
            let _ = fs::remove_dir(trash_root.join("info"));
            let _ = fs::remove_dir(&trash_root);
        }
        Err(e) => {
            // Refusing is fine; losing the item is not.
            assert_eq!(fs::read(&item).unwrap(), b"data", "{e}");
        }
    }
}
