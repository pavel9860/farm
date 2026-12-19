//! Adversarial SFTP tests: host-key checks with odd known_hosts files,
//! hostile servers and transfers that must never clobber.

use farm_core::jobs::{ConflictPolicy, JobManager, JobSpec};
use farm_core::vfs::sftp::{Answer, Prompter, Question, SftpUrl, SshSettings, parse_sftp_url};
use farm_core::vfs::{Limits, Location, Vfs};
use farm_testkit::{Options, TestServer, gen_key, write_key};
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;

/// Answers questions from a script and records them.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Answer>>,
    asked: Mutex<Vec<Question>>,
}

impl Script {
    fn new(answers: Vec<Answer>) -> Arc<Script> {
        Arc::new(Script {
            answers: Mutex::new(answers.into()),
            asked: Mutex::new(Vec::new()),
        })
    }
    fn asked(&self) -> Vec<Question> {
        self.asked.lock().unwrap().clone()
    }
}

impl Prompter for Script {
    fn ask(&self, q: Question, _: &AtomicBool) -> Answer {
        self.asked.lock().unwrap().push(q);
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Answer::Cancel)
    }
}

/// Settings in a temporary folder with one client key the server accepts.
fn setup(dir: &Path, opts: Options) -> (SshSettings, TestServer) {
    let mut settings = SshSettings::isolated();
    settings.known_hosts = Some(dir.join("known_hosts"));
    settings.local_user = "tester".into();
    settings.connect_timeout = Duration::from_secs(10);
    settings.op_timeout = Duration::from_secs(10);
    let key = gen_key();
    let path = dir.join("id_test");
    write_key(&path, &key, None);
    settings.default_keys.push(path);
    let server = TestServer::start(Options {
        client_keys: vec![key.public_key().clone()],
        ..opts
    });
    (settings, server)
}

fn url(server: &TestServer, path: &str) -> SftpUrl {
    parse_sftp_url(&format!("sftp://tester@127.0.0.1:{}{path}", server.port))
        .unwrap()
        .unwrap()
}

/// A known_hosts file with a byte that is not UTF-8 (a Latin-1 comment)
/// still refuses a changed key instead of treating the host as unknown.
#[test]
fn changed_key_is_refused_when_known_hosts_is_not_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, server) = setup(dir.path(), Options::default());
    let other = gen_key();
    let mut text = b"# caf\xe9 server\n".to_vec();
    text.extend_from_slice(
        format!(
            "[127.0.0.1]:{} {}\n",
            server.port,
            other.public_key().to_openssh().unwrap()
        )
        .as_bytes(),
    );
    std::fs::write(settings.known_hosts.as_ref().unwrap(), &text).unwrap();
    let script = Script::new(vec![Answer::Yes, Answer::Yes]);
    let err = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &settings,
        script.clone(),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(err.to_string().contains("HAS CHANGED"), "{err}");
    assert!(script.asked().is_empty(), "{:?}", script.asked());
    assert_eq!(
        std::fs::read(settings.known_hosts.as_ref().unwrap()).unwrap(),
        text
    );
    assert_eq!(server.controls.logins.load(Ordering::SeqCst), 0);
}

/// A known host is still known when other lines are not UTF-8.
#[test]
fn known_key_is_found_when_known_hosts_is_not_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, server) = setup(dir.path(), Options::default());
    let mut text = b"# \xff\xfe\n".to_vec();
    text.extend_from_slice(format!("{}\n", server.known_hosts_line()).as_bytes());
    std::fs::write(settings.known_hosts.as_ref().unwrap(), &text).unwrap();
    let script = Script::new(vec![]);
    farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &settings,
        script.clone(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(script.asked().is_empty());
}

/// A known_hosts that exists but cannot be read is not taken as empty:
/// nothing is asked and nothing connects.
#[test]
fn unreadable_known_hosts_refuses_to_connect() {
    let dir = tempfile::tempdir().unwrap();
    let (settings, server) = setup(dir.path(), Options::default());
    std::fs::create_dir(settings.known_hosts.as_ref().unwrap()).unwrap();
    let script = Script::new(vec![Answer::Yes]);
    let err = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &settings,
        script.clone(),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(script.asked().is_empty(), "{:?}", script.asked());
    assert!(err.to_string().contains("known_hosts"), "{err}");
    assert_ne!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(server.controls.logins.load(Ordering::SeqCst), 0);
}

/// A connected [`Vfs`] with the server's key trusted, and its root.
fn connected(dir: &Path, opts: Options) -> (TestServer, Vfs, Location) {
    connected_with(dir, opts, Vfs::default())
}

fn connected_with(dir: &Path, opts: Options, vfs: Vfs) -> (TestServer, Vfs, Location) {
    let (settings, server) = setup(dir, opts);
    std::fs::write(
        settings.known_hosts.as_ref().unwrap(),
        format!("{}\n", server.known_hosts_line()),
    )
    .unwrap();
    let (_, root) = vfs
        .connect_sftp(
            &url(&server, "/"),
            &settings,
            Script::new(vec![]),
            &AtomicBool::new(false),
        )
        .unwrap();
    (server, vfs, root)
}

/// Cancelling a download while the server never answers a listing ends
/// the job at once, not after the operation timeout (twice).
#[test]
fn download_planning_is_cancellable() {
    let dir = tempfile::tempdir().unwrap();
    let (server, vfs, root) = connected(dir.path(), Options::default());
    std::fs::create_dir_all(server.root.join("tree/sub")).unwrap();
    std::fs::write(server.root.join("tree/sub/f"), b"x").unwrap();
    server.controls.stall_lists.store(true, Ordering::SeqCst);
    let dest = dir.path().join("down");
    std::fs::create_dir(&dest).unwrap();
    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Extract {
            vfs: vfs.clone(),
            sources: vec![root.join("tree").unwrap()],
            dest: dest.clone(),
        },
        ConflictPolicy::Skip,
    );
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    m.cancel(id);
    let report = crate::jobs_common::finish(&m, id);
    server.controls.stall_lists.store(false, Ordering::SeqCst);
    assert!(report.cancelled);
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "cancel took {:?}",
        start.elapsed()
    );
}

/// Cancelling a copy for viewing (F3, quick view) while the server never
/// answers a read returns at once, not after the operation timeout.
#[test]
fn view_copy_is_cancellable_while_a_read_stalls() {
    let dir = tempfile::tempdir().unwrap();
    let (server, vfs, root) = connected(dir.path(), Options::default());
    std::fs::write(server.root.join("f.txt"), vec![b'a'; 4096]).unwrap();
    server.controls.stall.store(true, Ordering::SeqCst);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let loc = root.join("f.txt").unwrap();
    let worker = std::thread::spawn(move || {
        let start = Instant::now();
        let r = vfs.materialize(&loc, &flag);
        (r, start)
    });
    std::thread::sleep(Duration::from_millis(400));
    let asked = Instant::now();
    cancel.store(true, Ordering::SeqCst);
    let (result, _) = worker.join().unwrap();
    server.controls.stall.store(false, Ordering::SeqCst);
    assert!(result.is_err());
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "cancel took {:?}",
        asked.elapsed()
    );
}

/// A download of a tree with more entries than the limit (a server can
/// describe an endless one) is refused before anything is written.
#[test]
fn download_of_a_tree_over_the_entry_limit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_entries: 5,
        ..Limits::default()
    };
    let (server, vfs, root) = connected_with(dir.path(), Options::default(), Vfs::new(limits));
    let mut deep = server.root.join("tree");
    for i in 0..10 {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("f"), b"x").unwrap();
    let dest = dir.path().join("down");
    std::fs::create_dir(&dest).unwrap();
    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Extract {
            vfs: vfs.clone(),
            sources: vec![root.join("tree").unwrap()],
            dest: dest.clone(),
        },
        ConflictPolicy::Skip,
    );
    let (_, message) =
        crate::jobs_common::expect_error(&m, id, farm_core::jobs::ErrorAnswer::Abort);
    assert!(message.contains("more than 5 entries"), "{message}");
    crate::jobs_common::finish(&m, id);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
}

/// Names of `.farm-part-*` files left anywhere on the server.
fn leftovers(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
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

fn upload(
    vfs: &Vfs,
    root: &Location,
    src: &Path,
    policy: ConflictPolicy,
) -> farm_core::jobs::JobReport {
    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Upload {
            vfs: vfs.clone(),
            sources: vec![src.to_path_buf()],
            dest: root.clone(),
        },
        policy,
    );
    loop {
        match crate::jobs_common::next_notable(&m, id) {
            farm_core::jobs::JobEvent::Error { .. } => {
                m.answer_error(id, farm_core::jobs::ErrorAnswer::Skip)
            }
            farm_core::jobs::JobEvent::Finished { report, .. } => return report,
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// On a server whose plain rename replaces files, a file that appears
/// under the target name while an upload runs is not clobbered when the
/// server offers hardlink@openssh.com (a link never replaces anything).
#[test]
fn upload_never_clobbers_a_file_that_appears_on_a_replacing_server() {
    let dir = tempfile::tempdir().unwrap();
    let opts = Options {
        hardlink: true,
        clobbering_rename: true,
        ..Options::default()
    };
    let (server, vfs, root) = connected(dir.path(), opts);
    let src = dir.path().join("t.txt");
    std::fs::write(&src, b"uploaded").unwrap();
    *server.controls.race_create.lock().unwrap() = Some(("t.txt".into(), b"precious".to_vec()));
    let report = upload(&vfs, &root, &src, ConflictPolicy::Skip);
    assert_eq!(
        std::fs::read(server.root.join("t.txt")).unwrap(),
        b"precious"
    );
    assert!(
        report.errors.iter().any(|(_, m)| m.contains("appeared")),
        "{report:?}"
    );
    assert!(
        leftovers(&server.root).is_empty(),
        "{:?}",
        leftovers(&server.root)
    );
}

/// The same server without a race: uploads land, nothing is left behind.
#[test]
fn upload_through_a_hard_link_leaves_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let opts = Options {
        hardlink: true,
        clobbering_rename: true,
        ..Options::default()
    };
    let (server, vfs, root) = connected(dir.path(), opts);
    let src = dir.path().join("t.txt");
    std::fs::write(&src, b"uploaded").unwrap();
    let report = upload(&vfs, &root, &src, ConflictPolicy::Skip);
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(
        std::fs::read(server.root.join("t.txt")).unwrap(),
        b"uploaded"
    );
    assert!(
        leftovers(&server.root).is_empty(),
        "{:?}",
        leftovers(&server.root)
    );
}
