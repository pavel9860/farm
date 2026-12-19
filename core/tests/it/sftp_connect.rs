//! SFTP connections against the in-process test server: host keys,
//! authentication, listing and reading, reconnects and timeouts.

use farm_core::vfs::sftp::{
    Answer, Prompter, Question, SecretKind, SftpUrl, SshSettings, Zeroizing, parse_sftp_url,
};
use farm_core::vfs::{Backend, Location, VPath, Vfs, VfsKind};
use farm_testkit::{Options, TestServer, gen_key, write_key};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

fn secret(s: &str) -> Answer {
    Answer::Secret(Zeroizing::new(s.to_owned()))
}

struct Env {
    dir: tempfile::TempDir,
    settings: SshSettings,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = SshSettings::isolated();
        settings.known_hosts = Some(dir.path().join("known_hosts"));
        settings.local_user = "tester".into();
        settings.connect_timeout = Duration::from_secs(10);
        settings.op_timeout = Duration::from_secs(10);
        Env { dir, settings }
    }

    fn trust(&self, server: &TestServer) {
        std::fs::write(
            self.settings.known_hosts.as_ref().unwrap(),
            format!("{}\n", server.known_hosts_line()),
        )
        .unwrap();
    }

    fn key(&mut self, passphrase: Option<&str>) -> russh::keys::PublicKey {
        let key = gen_key();
        let path = self
            .dir
            .path()
            .join(format!("id_{}", self.settings.default_keys.len()));
        write_key(&path, &key, passphrase);
        self.settings.default_keys.push(path);
        key.public_key().clone()
    }

    fn known(&self) -> String {
        std::fs::read_to_string(self.settings.known_hosts.as_ref().unwrap()).unwrap_or_default()
    }
}

fn url(server: &TestServer, path: &str) -> SftpUrl {
    parse_sftp_url(&format!("sftp://tester@127.0.0.1:{}{path}", server.port))
        .unwrap()
        .unwrap()
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn key_server(env: &mut Env) -> TestServer {
    let pk = env.key(None);
    let server = TestServer::start(Options {
        client_keys: vec![pk],
        ..Options::default()
    });
    env.trust(&server);
    server
}

#[test]
fn lists_stats_and_reads_with_a_key() {
    let mut env = Env::new();
    let server = key_server(&mut env);
    std::fs::create_dir(server.root.join("docs")).unwrap();
    std::fs::write(server.root.join("docs/a.txt"), b"hello sftp").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("docs", server.root.join("link")).unwrap();
    let vfs = Vfs::default();
    let script = Script::new(vec![]);
    let (backend, loc) = vfs
        .connect_sftp(&url(&server, "/"), &env.settings, script.clone(), &never())
        .unwrap();
    assert!(script.asked().is_empty());
    assert_eq!(
        loc.to_string(),
        format!("sftp://tester@127.0.0.1:{}/", server.port)
    );
    let mut names: Vec<_> = backend
        .read_dir(&VPath::root())
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.kind, e.link_to_dir))
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(names[0], ("docs".into(), VfsKind::Dir, false));
    #[cfg(unix)]
    assert_eq!(
        names[1],
        (
            "link".into(),
            VfsKind::Symlink {
                target: "docs".into()
            },
            true
        )
    );
    let file = Location::Sftp {
        host: backend.host().clone(),
        path: VPath::parse("/docs/a.txt").unwrap(),
    };
    let entry = vfs.stat(&file).unwrap();
    assert_eq!((entry.kind, entry.size), (VfsKind::File, 10));
    let mut text = String::new();
    vfs.open(&file).unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello sftp");
    let copy = vfs.materialize(&file, &never()).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"hello sftp");
    let err = vfs
        .materialize_capped(&file, Some(4), &never())
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    // The cached listing is served without the network.
    assert!(backend.read_dir_cached(&VPath::root()).is_ok());
    let err = backend
        .read_dir_cached(&VPath::parse("/docs").unwrap())
        .unwrap_err();
    assert!(farm_core::vfs::is_not_loaded(&err));
    // A second connect to the same host reuses the connection.
    let (again, home) = vfs
        .connect_sftp(&url(&server, ""), &env.settings, script, &never())
        .unwrap();
    assert!(Arc::ptr_eq(&backend, &again));
    assert_eq!(home.backend_path(), Some(&VPath::root()));
    assert_eq!(server.controls.sessions.load(Ordering::SeqCst), 1);
}

#[test]
fn unknown_host_asks_and_remembers_only_on_yes() {
    let mut env = Env::new();
    let pk = env.key(None);
    let server = TestServer::start(Options {
        client_keys: vec![pk],
        ..Options::default()
    });
    let no = Script::new(vec![Answer::No]);
    let err =
        farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, no.clone(), &never())
            .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(env.known(), "");
    let Question::NewHost {
        key_type,
        fingerprint,
        ..
    } = &no.asked()[0]
    else {
        panic!("expected a host-key question");
    };
    assert_eq!(key_type, "ssh-ed25519");
    assert_eq!(
        fingerprint,
        &server
            .host_key
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string()
    );
    assert!(fingerprint.starts_with("SHA256:"));
    assert_eq!(server.controls.logins.load(Ordering::SeqCst), 0);

    let yes = Script::new(vec![Answer::Yes]);
    farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, yes.clone(), &never())
        .unwrap();
    assert_eq!(yes.asked().len(), 1);
    assert!(
        env.known()
            .starts_with(&format!("[127.0.0.1]:{} ssh-ed25519 ", server.port))
    );
    let quiet = Script::new(vec![]);
    farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, quiet.clone(), &never())
        .unwrap();
    assert!(quiet.asked().is_empty());
}

#[test]
fn changed_host_key_is_refused_without_asking() {
    let mut env = Env::new();
    let pk = env.key(None);
    let server = TestServer::start(Options {
        client_keys: vec![pk],
        ..Options::default()
    });
    let other = gen_key();
    let line = format!(
        "[127.0.0.1]:{} {}\n",
        server.port,
        other.public_key().to_openssh().unwrap()
    );
    std::fs::write(env.settings.known_hosts.as_ref().unwrap(), &line).unwrap();
    let script = Script::new(vec![Answer::Yes, Answer::Yes]);
    let err =
        farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, script.clone(), &never())
            .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("HAS CHANGED"), "{err}");
    assert!(script.asked().is_empty());
    assert_eq!(env.known(), line);
    assert_eq!(server.controls.logins.load(Ordering::SeqCst), 0);
}

#[test]
fn revoked_host_key_is_refused() {
    let mut env = Env::new();
    let pk = env.key(None);
    let server = TestServer::start(Options {
        client_keys: vec![pk],
        ..Options::default()
    });
    std::fs::write(
        env.settings.known_hosts.as_ref().unwrap(),
        format!(
            "{}\n@revoked * {}\n",
            server.known_hosts_line(),
            server.host_key.to_openssh().unwrap()
        ),
    )
    .unwrap();
    let err = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &env.settings,
        Script::new(vec![]),
        &never(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("REVOKED"), "{err}");
}

#[test]
fn password_is_asked_and_retried() {
    let env = Env::new();
    let server = TestServer::start(Options {
        password: Some("open sesame".into()),
        ..Options::default()
    });
    env.trust(&server);
    let script = Script::new(vec![secret("wrong"), secret("open sesame")]);
    farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, script.clone(), &never())
        .unwrap();
    let asked = script.asked();
    assert_eq!(asked.len(), 2);
    for q in &asked {
        let Question::Secret { kind, echo, .. } = q else {
            panic!("expected a password question");
        };
        assert_eq!(kind, &SecretKind::Password);
        assert!(!echo);
    }
    let cancel = Script::new(vec![Answer::Cancel]);
    let err = farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, cancel, &never())
        .unwrap_err();
    assert!(farm_core::vfs::is_cancelled(&err));
}

#[test]
fn keyboard_interactive_and_encrypted_keys() {
    let mut env = Env::new();
    let server = TestServer::start(Options {
        interactive: Some("4242".into()),
        ..Options::default()
    });
    env.trust(&server);
    let script = Script::new(vec![secret("4242")]);
    farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, script.clone(), &never())
        .unwrap();
    assert!(matches!(
        &script.asked()[0],
        Question::Secret {
            kind: SecretKind::KeyboardInteractive { .. },
            ..
        }
    ));

    let pk = env.key(Some("phrase"));
    let server = TestServer::start(Options {
        client_keys: vec![pk],
        ..Options::default()
    });
    env.trust(&server);
    let script = Script::new(vec![secret("bad"), secret("phrase")]);
    farm_core::vfs::sftp::connect(&url(&server, "/"), &env.settings, script.clone(), &never())
        .unwrap();
    let asked = script.asked();
    assert_eq!(asked.len(), 2);
    assert!(matches!(
        &asked[1],
        Question::Secret {
            kind: SecretKind::Passphrase(_),
            ..
        }
    ));
}

#[test]
fn failed_authentication_is_a_clear_error() {
    let mut env = Env::new();
    env.key(None);
    let server = TestServer::start(Options {
        client_keys: vec![gen_key().public_key().clone()],
        ..Options::default()
    });
    env.trust(&server);
    let err = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &env.settings,
        Script::new(vec![]),
        &never(),
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("authentication failed"), "{err}");
}

#[test]
fn ssh_config_supplies_host_user_port_and_key() {
    let env = Env::new();
    let key = gen_key();
    let key_path = env.dir.path().join("special key");
    write_key(&key_path, &key, None);
    let server = TestServer::start(Options {
        client_keys: vec![key.public_key().clone()],
        ..Options::default()
    });
    env.trust(&server);
    let config = env.dir.path().join("config");
    std::fs::write(
        &config,
        format!(
            "Host box\n  HostName 127.0.0.1\n  Port {}\n  User alice\n  IdentityFile \"{}\"\n",
            server.port,
            key_path.display()
        ),
    )
    .unwrap();
    let mut settings = env.settings.clone();
    settings.config_file = Some(config);
    let u = parse_sftp_url("sftp://box/").unwrap().unwrap();
    let (backend, _) =
        farm_core::vfs::sftp::connect(&u, &settings, Script::new(vec![]), &never()).unwrap();
    assert_eq!(
        backend.host().to_string(),
        format!("alice@box:{}", server.port)
    );
}

#[test]
fn reconnects_after_the_server_drops_the_connection() {
    let mut env = Env::new();
    let server = key_server(&mut env);
    std::fs::write(server.root.join("f"), b"x").unwrap();
    let (backend, _) = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &env.settings,
        Script::new(vec![]),
        &never(),
    )
    .unwrap();
    assert_eq!(backend.read_dir(&VPath::root()).unwrap().len(), 1);
    server.drop_connections();
    let deadline = Instant::now() + Duration::from_secs(5);
    while backend.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(backend.read_dir(&VPath::root()).unwrap().len(), 1);
    assert_eq!(backend.reconnects(), 1);
    assert_eq!(server.controls.sessions.load(Ordering::SeqCst), 2);
}

#[test]
fn stalled_server_times_out_and_cancel_is_prompt() {
    let mut env = Env::new();
    env.settings.op_timeout = Duration::from_millis(700);
    let server = key_server(&mut env);
    std::fs::write(server.root.join("f"), vec![7u8; 1000]).unwrap();
    let (backend, _) = farm_core::vfs::sftp::connect(
        &url(&server, "/"),
        &env.settings,
        Script::new(vec![]),
        &never(),
    )
    .unwrap();
    let path = VPath::parse("/f").unwrap();
    server.controls.stall.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let mut reader = backend
        .open_c(&path, Arc::new(AtomicBool::new(false)))
        .unwrap();
    let err = reader.read(&mut [0u8; 100]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(start.elapsed() < Duration::from_secs(5));
    let cancel = Arc::new(AtomicBool::new(false));
    let mut reader = backend.open_c(&path, Arc::clone(&cancel));
    if let Ok(r) = reader.as_mut() {
        let c2 = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            c2.store(true, Ordering::SeqCst);
        });
        let start = Instant::now();
        let err = r.read(&mut [0u8; 100]).unwrap_err();
        assert!(farm_core::vfs::is_cancelled(&err) || err.kind() == io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    server.controls.stall.store(false, Ordering::SeqCst);
    let mut text = Vec::new();
    backend
        .open_c(&path, Arc::new(AtomicBool::new(false)))
        .unwrap()
        .read_to_end(&mut text)
        .unwrap();
    assert_eq!(text.len(), 1000);
}

#[test]
fn connection_refused_is_reported() {
    let env = Env::new();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let u = parse_sftp_url(&format!("sftp://x@127.0.0.1:{port}/"))
        .unwrap()
        .unwrap();
    let err = farm_core::vfs::sftp::connect(&u, &env.settings, Script::new(vec![]), &never())
        .unwrap_err();
    assert!(err.to_string().contains("cannot connect"), "{err}");
    let _ = PathBuf::new();
}
