//! SFTP transfers and remote changes as jobs against the in-process test
//! server: uploads and downloads with every conflict policy, cancelling
//! mid-transfer, delete, make folder and rename.

use crate::jobs_common::{TIMEOUT, finish, run_ok};
use farm_core::jobs::{ConflictPolicy, JobEvent, JobManager, JobSpec};
use farm_core::vfs::sftp::{Answer, Prompter, Question, SshSettings, parse_sftp_url};
use farm_core::vfs::{Location, Vfs};
use farm_testkit::{Options, TestServer, gen_key, write_key};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime};

struct NoAnswers;

impl Prompter for NoAnswers {
    fn ask(&self, _: Question, _: &AtomicBool) -> Answer {
        Answer::Cancel
    }
}

struct Env {
    _dir: tempfile::TempDir,
    local: PathBuf,
    server: TestServer,
    vfs: Vfs,
    root: Location,
}

impl Env {
    fn new(posix_rename: bool, io_delay: Duration) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let key = gen_key();
        let key_path = dir.path().join("id_test");
        write_key(&key_path, &key, None);
        let server = TestServer::start(Options {
            client_keys: vec![key.public_key().clone()],
            posix_rename,
            io_delay,
            ..Options::default()
        });
        let mut settings = SshSettings::isolated();
        settings.known_hosts = Some(dir.path().join("known_hosts"));
        fs::write(
            settings.known_hosts.as_ref().unwrap(),
            format!("{}\n", server.known_hosts_line()),
        )
        .unwrap();
        settings.default_keys = vec![key_path];
        settings.local_user = "tester".into();
        let url = parse_sftp_url(&format!("sftp://tester@127.0.0.1:{}/", server.port))
            .unwrap()
            .unwrap();
        let vfs = Vfs::default();
        let (_, root) = vfs
            .connect_sftp(
                &url,
                &settings,
                Arc::new(NoAnswers),
                &AtomicBool::new(false),
            )
            .unwrap();
        let local = dir.path().join("local");
        fs::create_dir(&local).unwrap();
        Env {
            _dir: dir,
            local,
            server,
            vfs,
            root,
        }
    }

    fn remote(&self, path: &str) -> Location {
        let mut loc = self.root.clone();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            loc = loc.join(part).unwrap();
        }
        loc
    }

    fn upload(&self, sources: Vec<PathBuf>, dest: &str) -> JobSpec {
        JobSpec::Upload {
            vfs: self.vfs.clone(),
            sources,
            dest: self.remote(dest),
        }
    }

    fn download(&self, sources: &[&str], dest: &Path) -> JobSpec {
        JobSpec::Extract {
            vfs: self.vfs.clone(),
            sources: sources.iter().map(|s| self.remote(s)).collect(),
            dest: dest.to_path_buf(),
        }
    }

    fn leftovers(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack = vec![self.server.root.clone()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let e = e.unwrap();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with(".farm-part") {
                    found.push(name);
                }
                if e.file_type().unwrap().is_dir() {
                    stack.push(e.path());
                }
            }
        }
        found
    }
}

/// Runs `spec`, answering every error with Skip.
fn run_skipping(spec: JobSpec) -> farm_core::jobs::JobReport {
    let mut m = JobManager::new();
    let id = m.submit(spec, ConflictPolicy::Skip);
    loop {
        match crate::jobs_common::next_notable(&m, id) {
            JobEvent::Error { .. } => m.answer_error(id, farm_core::jobs::ErrorAnswer::Skip),
            JobEvent::Finished { report, .. } => return report,
            other => panic!("unexpected {other:?}"),
        }
    }
}

fn set_mtime(path: &Path, secs_ago: u64) {
    let t = SystemTime::now() - Duration::from_secs(secs_ago);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

#[test]
fn upload_tree_and_download_it_back() {
    let env = Env::new(true, Duration::ZERO);
    let src = env.local.join("tree");
    fs::create_dir_all(src.join("sub/deep")).unwrap();
    fs::write(src.join("a.txt"), b"alpha").unwrap();
    fs::write(src.join("sub/deep/b.bin"), vec![7u8; 3 << 20]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", src.join("link")).unwrap();
    set_mtime(&src.join("a.txt"), 3600);

    let report = run_ok(env.upload(vec![src.clone()], "/"), ConflictPolicy::Skip);
    assert!(!report.cancelled, "{report:?}");
    assert_eq!(report.files_done, 2);
    let up = env.server.root.join("tree");
    assert_eq!(fs::read(up.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(fs::read(up.join("sub/deep/b.bin")).unwrap().len(), 3 << 20);
    assert!(
        fs::symlink_metadata(up.join("link")).is_err(),
        "links are not uploaded"
    );
    #[cfg(unix)]
    assert_eq!(report.skipped, 1);
    let local_m = fs::metadata(src.join("a.txt")).unwrap().modified().unwrap();
    let remote_m = fs::metadata(up.join("a.txt")).unwrap().modified().unwrap();
    let diff = local_m
        .duration_since(remote_m)
        .unwrap_or_else(|e| e.duration());
    assert!(diff < Duration::from_secs(2), "mtime kept");
    assert!(env.leftovers().is_empty());

    let back = env.local.join("back");
    fs::create_dir(&back).unwrap();
    let report = run_ok(env.download(&["/tree"], &back), ConflictPolicy::Skip);
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(fs::read(back.join("tree/a.txt")).unwrap(), b"alpha");
    assert_eq!(
        fs::read(back.join("tree/sub/deep/b.bin")).unwrap(),
        vec![7u8; 3 << 20]
    );
}

fn conflict_case(policy: ConflictPolicy, posix: bool) -> (Env, PathBuf) {
    let env = Env::new(posix, Duration::ZERO);
    let src = env.local.join("f.txt");
    fs::write(&src, b"new contents").unwrap();
    fs::write(env.server.root.join("f.txt"), b"old").unwrap();
    set_mtime(&env.server.root.join("f.txt"), 7200);
    let report = run_ok(env.upload(vec![src.clone()], "/"), policy);
    assert!(report.errors.is_empty(), "{policy:?}: {report:?}");
    (env, src)
}

#[test]
fn upload_conflict_policies() {
    let (env, _) = conflict_case(ConflictPolicy::Skip, true);
    assert_eq!(fs::read(env.server.root.join("f.txt")).unwrap(), b"old");

    for posix in [true, false] {
        let (env, _) = conflict_case(ConflictPolicy::Overwrite, posix);
        assert_eq!(
            fs::read(env.server.root.join("f.txt")).unwrap(),
            b"new contents"
        );
        assert!(env.leftovers().is_empty());
    }

    let (env, _) = conflict_case(ConflictPolicy::RenameNew, true);
    assert_eq!(fs::read(env.server.root.join("f.txt")).unwrap(), b"old");
    assert_eq!(
        fs::read(env.server.root.join("f (1).txt")).unwrap(),
        b"new contents"
    );

    let (env, _) = conflict_case(ConflictPolicy::OverwriteIfNewer, true);
    assert_eq!(
        fs::read(env.server.root.join("f.txt")).unwrap(),
        b"new contents"
    );
}

#[test]
fn upload_overwrite_if_newer_keeps_a_newer_remote_file() {
    let env = Env::new(true, Duration::ZERO);
    let src = env.local.join("f.txt");
    fs::write(&src, b"older local").unwrap();
    set_mtime(&src, 7200);
    fs::write(env.server.root.join("f.txt"), b"newer remote").unwrap();
    let report = run_ok(env.upload(vec![src], "/"), ConflictPolicy::OverwriteIfNewer);
    assert_eq!(report.skipped, 1);
    assert_eq!(
        fs::read(env.server.root.join("f.txt")).unwrap(),
        b"newer remote"
    );
}

#[test]
fn upload_asks_on_conflict_and_cancel_answer_keeps_the_file() {
    let env = Env::new(true, Duration::ZERO);
    let src = env.local.join("f.txt");
    fs::write(&src, b"new").unwrap();
    fs::write(env.server.root.join("f.txt"), b"old").unwrap();
    let mut m = JobManager::new();
    let id = m.submit(env.upload(vec![src], "/"), ConflictPolicy::Ask);
    match crate::jobs_common::next_notable(&m, id) {
        JobEvent::Conflict { .. } => m.answer_conflict(
            id,
            farm_core::jobs::ConflictResolution {
                answer: farm_core::jobs::ConflictAnswer::Cancel,
                apply_to_all: false,
            },
        ),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let report = finish(&m, id);
    assert!(report.cancelled);
    assert_eq!(fs::read(env.server.root.join("f.txt")).unwrap(), b"old");
    assert!(env.leftovers().is_empty());
}

#[test]
fn download_conflict_policies() {
    for (policy, expect, numbered) in [
        (ConflictPolicy::Skip, &b"local"[..], false),
        (ConflictPolicy::Overwrite, &b"remote"[..], false),
        (ConflictPolicy::RenameNew, &b"local"[..], true),
    ] {
        let env = Env::new(true, Duration::ZERO);
        fs::write(env.server.root.join("f.txt"), b"remote").unwrap();
        fs::write(env.local.join("f.txt"), b"local").unwrap();
        let report = run_ok(env.download(&["/f.txt"], &env.local), policy);
        assert!(report.errors.is_empty(), "{policy:?}: {report:?}");
        assert_eq!(
            fs::read(env.local.join("f.txt")).unwrap(),
            expect,
            "{policy:?}"
        );
        assert_eq!(env.local.join("f (1).txt").exists(), numbered, "{policy:?}");
    }
}

fn wait_for_bytes(m: &JobManager) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < deadline, "no progress");
        if let Some(JobEvent::Progress { progress, .. }) = m.wait_event(TIMEOUT)
            && progress.bytes_done > 0
        {
            return;
        }
    }
}

#[test]
fn cancelled_upload_leaves_no_partial_file() {
    let env = Env::new(true, Duration::from_millis(30));
    let src = env.local.join("big.bin");
    fs::write(&src, vec![1u8; 8 << 20]).unwrap();
    fs::write(env.server.root.join("big.bin"), b"keep me").unwrap();
    let mut m = JobManager::new();
    let id = m.submit(env.upload(vec![src], "/"), ConflictPolicy::Overwrite);
    wait_for_bytes(&m);
    m.cancel(id);
    let report = finish(&m, id);
    assert!(report.cancelled);
    assert_eq!(
        fs::read(env.server.root.join("big.bin")).unwrap(),
        b"keep me"
    );
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());
}

#[test]
fn cancelled_download_leaves_no_partial_file() {
    let env = Env::new(true, Duration::from_millis(30));
    fs::write(env.server.root.join("big.bin"), vec![2u8; 8 << 20]).unwrap();
    let mut m = JobManager::new();
    let id = m.submit(
        env.download(&["/big.bin"], &env.local),
        ConflictPolicy::Skip,
    );
    wait_for_bytes(&m);
    m.cancel(id);
    let report = finish(&m, id);
    assert!(report.cancelled);
    let names: Vec<_> = fs::read_dir(&env.local)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn remote_mkdir_rename_and_delete() {
    let env = Env::new(false, Duration::ZERO);
    let r = run_ok(
        JobSpec::RemoteMkdir {
            vfs: env.vfs.clone(),
            dir: env.remote("/a/b"),
        },
        ConflictPolicy::Skip,
    );
    assert!(r.errors.is_empty(), "{r:?}");
    assert!(env.server.root.join("a/b").is_dir());
    let again = run_skipping(JobSpec::RemoteMkdir {
        vfs: env.vfs.clone(),
        dir: env.remote("/a/b"),
    });
    assert!(!again.errors.is_empty(), "existing folder is an error");

    fs::write(env.server.root.join("a/b/x.txt"), b"x").unwrap();
    fs::write(env.server.root.join("a/y.txt"), b"y").unwrap();
    let refused = run_skipping(JobSpec::RemoteRename {
        vfs: env.vfs.clone(),
        from: env.remote("/a/b/x.txt"),
        to: env.remote("/a/y.txt"),
    });
    assert!(!refused.errors.is_empty(), "rename never replaces");
    assert_eq!(fs::read(env.server.root.join("a/y.txt")).unwrap(), b"y");
    let ok = run_ok(
        JobSpec::RemoteRename {
            vfs: env.vfs.clone(),
            from: env.remote("/a/b/x.txt"),
            to: env.remote("/a/z.txt"),
        },
        ConflictPolicy::Skip,
    );
    assert!(ok.errors.is_empty(), "{ok:?}");
    assert_eq!(fs::read(env.server.root.join("a/z.txt")).unwrap(), b"x");

    let outside = env._dir.path().join("outside.txt");
    fs::write(&outside, b"precious").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, env.server.root.join("a/b/link")).unwrap();
    let del = run_ok(
        JobSpec::RemoteDelete {
            vfs: env.vfs.clone(),
            paths: vec![env.remote("/a")],
        },
        ConflictPolicy::Skip,
    );
    assert!(del.errors.is_empty(), "{del:?}");
    assert!(!env.server.root.join("a").exists());
    assert_eq!(fs::read(&outside).unwrap(), b"precious");
}

#[test]
fn deleting_the_root_is_refused() {
    let env = Env::new(true, Duration::ZERO);
    fs::write(env.server.root.join("keep.txt"), b"k").unwrap();
    let r = run_ok(
        JobSpec::RemoteDelete {
            vfs: env.vfs.clone(),
            paths: vec![env.remote("/")],
        },
        ConflictPolicy::Skip,
    );
    assert!(!r.errors.is_empty());
    assert!(env.server.root.join("keep.txt").exists());
}

mod panel {
    use super::*;
    use farm_core::panel::PanelState;
    use farm_core::sort::SortMode;
    use farm_core::vfs::{Backend, VPath, is_not_loaded};
    use std::ffi::OsStr;

    fn names(p: &PanelState) -> Vec<String> {
        p.entries().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn browsing_a_host_uses_cached_listings_only() {
        let env = Env::new(true, Duration::ZERO);
        fs::create_dir_all(env.server.root.join("docs/inner")).unwrap();
        fs::write(env.server.root.join("docs/a.txt"), b"a").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("docs", env.server.root.join("ln")).unwrap();
        let (host, _) = env.root.sftp().unwrap();
        let sftp = env.vfs.sftp_backend(host).unwrap();
        let never = AtomicBool::new(false);
        sftp.list_c(&VPath::root(), &never).unwrap();

        let mut p = PanelState::open(&env.local, SortMode::default()).unwrap();
        p.open_remote(sftp.clone() as Arc<dyn Backend>, &env.root)
            .unwrap();
        assert!(p.is_remote() && p.is_virtual() && !p.is_archive());
        assert_eq!(p.host_dir(), env.local.as_path());
        assert_eq!(p.display_dir(), env.root.to_string());
        assert!(names(&p).contains(&"docs".to_string()));
        #[cfg(unix)]
        {
            use farm_core::entry::EntryKind;
            let ln = p.entries().find(|e| e.name == "ln").unwrap();
            assert!(
                matches!(ln.kind, EntryKind::Symlink { .. }) && ln.is_dir(),
                "a link to a folder is enterable"
            );
        }

        p.go_parent().unwrap();
        assert_eq!(p.display_dir(), env.root.to_string(), "`..` at / stays");

        let err = p.change_dir(std::path::Path::new("docs")).unwrap_err();
        assert!(is_not_loaded(&err), "{err}");
        let docs = VPath::root().join("docs").unwrap();
        sftp.list_c(&docs, &never).unwrap();
        p.change_dir(std::path::Path::new("docs")).unwrap();
        assert_eq!(p.display_dir(), format!("{}docs", env.root));
        assert_eq!(p.location(), env.remote("/docs"));
        let row = p
            .entries()
            .find(|e| e.name == "a.txt")
            .unwrap()
            .path
            .clone();
        assert_eq!(p.location_of(&row), env.remote("/docs/a.txt"));
        assert!(
            fs::metadata(&row).is_err(),
            "synthetic paths never reach the disk"
        );

        p.go_parent().unwrap();
        assert_eq!(p.cursor_entry().unwrap().file_name, OsStr::new("docs"));
        p.change_dir(&env.local).unwrap();
        assert!(!p.is_remote());
        assert_eq!(p.cwd(), env.local.as_path());
    }
}
