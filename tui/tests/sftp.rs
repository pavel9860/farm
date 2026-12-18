//! SFTP hosts in the panels, against the in-process test server: opening
//! `sftp://` from the command line, the host-key and password dialogs,
//! browsing, refusing actions that do not work on hosts, and transfers
//! and changes as jobs.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::vfs::sftp::SshSettings;
use farm_testkit::{Options, TestServer, gen_key, write_key};
use farm_tui::app::App;
use farm_tui::app::dialog::{ConfirmKind, Dialog};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// A key press tried on a host.
type Try = Box<dyn Fn(&mut App)>;

struct Env {
    dir: tempfile::TempDir,
    left: PathBuf,
    right: PathBuf,
    server: TestServer,
    settings: SshSettings,
}

impl Env {
    /// A server accepting `password`, or a generated key when `None`;
    /// its host key is trusted unless `unknown`.
    fn new(password: Option<&str>, unknown: bool) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = SshSettings::isolated();
        settings.known_hosts = Some(dir.path().join("known_hosts"));
        settings.local_user = "tester".into();
        settings.connect_timeout = Duration::from_secs(10);
        settings.op_timeout = Duration::from_secs(10);
        let mut opts = Options {
            password: password.map(str::to_owned),
            ..Options::default()
        };
        if password.is_none() {
            let key = gen_key();
            let path = dir.path().join("id_test");
            write_key(&path, &key, None);
            settings.default_keys = vec![path];
            opts.client_keys = vec![key.public_key().clone()];
        }
        let server = TestServer::start(opts);
        if !unknown {
            fs::write(
                settings.known_hosts.as_ref().unwrap(),
                format!("{}\n", server.known_hosts_line()),
            )
            .unwrap();
        }
        let left = dir.path().join("left");
        let right = dir.path().join("right");
        fs::create_dir(&left).unwrap();
        fs::create_dir(&right).unwrap();
        Env {
            dir,
            left,
            right,
            server,
            settings,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("sftp://tester@127.0.0.1:{}{path}", self.server.port)
    }

    fn app(&self) -> App {
        let mut app = app(&self.left, &self.right);
        app.set_ssh_settings(self.settings.clone());
        app
    }
}

fn names(app: &App, i: usize) -> Vec<String> {
    app.panel(i).entries().map(|e| e.name.clone()).collect()
}

fn command(app: &mut App, line: &str) {
    type_text(app, line);
    key(app, KeyCode::Enter);
}

fn message(app: &App) -> Option<String> {
    match app.dialog()? {
        Dialog::Message(m) => Some(m.lines.join(" ")),
        _ => None,
    }
}

fn connect(env: &Env, app: &mut App, path: &str) {
    command(app, &env.url(path));
    assert!(
        pump_until(app, WAIT, |a| a.active_panel().is_remote()
            && !a.sftp_busy()),
        "not connected: {:?}",
        message(app)
    );
}

#[test]
fn opening_a_url_asks_for_the_host_key_and_password_then_browses() {
    let env = Env::new(Some("s3cret"), true);
    fs::create_dir(env.server.root.join("docs")).unwrap();
    fs::write(env.server.root.join("docs/readme.txt"), b"remote text").unwrap();
    let mut app = env.app();
    command(&mut app, &format!("cd {}", env.url("/")));
    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.dialog(),
        Some(Dialog::Confirm(c)) if c.kind == ConfirmKind::TrustHost
    )));
    let Some(Dialog::Confirm(c)) = app.dialog() else {
        unreachable!()
    };
    assert_eq!(c.focus, 1, "Enter alone does not trust");
    assert!(
        c.lines.iter().any(|l| l.starts_with("SHA256:")),
        "{:?}",
        c.lines
    );
    assert!(
        c.lines.iter().any(|l| l.contains("ssh-ed25519")),
        "{:?}",
        c.lines
    );
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);

    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.dialog(),
        Some(Dialog::Secret(_))
    )));
    type_text(&mut app, "wrong");
    let buf = render(&mut app, W, H);
    assert!(!contains(&buf, "wrong"), "the password is masked");
    assert!(contains(&buf, "•••••"), "{}", dump(&buf));
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| match a.dialog() {
        Some(Dialog::Secret(s)) => s.is_empty() && s.lines.iter().any(|l| l.contains("Wrong")),
        _ => false,
    }));
    type_text(&mut app, "s3cret");
    key(&mut app, KeyCode::Enter);
    assert!(
        pump_until(&mut app, WAIT, |a| a.active_panel().is_remote()),
        "{:?}",
        message(&app)
    );
    assert!(
        fs::read_to_string(env.settings.known_hosts.as_ref().unwrap())
            .unwrap()
            .contains(&format!("[127.0.0.1]:{}", env.server.port)),
        "the accepted key is remembered"
    );
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, &env.url("/")), "{}", dump(&buf));
    assert_eq!(names(&app, 0), ["..", "docs"]);
    assert!(
        app.folder_history()
            .iter()
            .any(|p| p.to_str() == Some(env.url("/").as_str())),
        "{:?}",
        app.folder_history()
    );

    goto(&mut app, "docs");
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| names(a, 0) == ["..", "readme.txt"]));
    assert!(contains(&render(&mut app, W, H), &env.url("/docs")));
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert_eq!(cursor_name(&app), "docs");
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.active_panel().location().to_string(),
        env.url("/"),
        ".. at / stays"
    );
    assert_eq!(
        app.watched_dirs()[0],
        env.left,
        "the local folder stays watched"
    );

    command(&mut app, "cd /docs");
    assert!(pump_until(&mut app, WAIT, |a| names(a, 0) == ["..", "readme.txt"]));
    assert_eq!(app.active_panel().location().to_string(), env.url("/docs"));
}

#[test]
fn an_untrusted_host_key_is_not_accepted_by_enter_or_esc() {
    let env = Env::new(Some("pw"), true);
    let mut app = env.app();
    command(&mut app, &env.url("/"));
    assert!(pump_until(&mut app, WAIT, |a| matches!(
        a.dialog(),
        Some(Dialog::Confirm(_))
    )));
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| message(a).is_some()));
    assert!(
        message(&app).unwrap().contains("not accepted"),
        "{:?}",
        message(&app)
    );
    assert!(!app.active_panel().is_remote());
    assert_eq!(
        fs::read_to_string(env.settings.known_hosts.as_ref().unwrap()).unwrap_or_default(),
        ""
    );
}

#[test]
fn a_changed_host_key_is_refused_loudly() {
    let env = Env::new(None, true);
    let other = gen_key();
    let line = format!(
        "[127.0.0.1]:{} {}\n",
        env.server.port,
        other.public_key().to_openssh().unwrap()
    );
    fs::write(env.settings.known_hosts.as_ref().unwrap(), &line).unwrap();
    let mut app = env.app();
    command(&mut app, &env.url("/"));
    assert!(pump_until(&mut app, WAIT, |a| message(a).is_some()));
    let text = message(&app).unwrap();
    assert!(text.contains("CHANGED"), "{text}");
    assert!(!app.active_panel().is_remote());
    assert_eq!(
        fs::read_to_string(env.settings.known_hosts.as_ref().unwrap()).unwrap(),
        line
    );
}

#[test]
fn connect_dialog_builds_the_address() {
    let env = Env::new(None, false);
    fs::write(env.server.root.join("f.txt"), b"x").unwrap();
    let mut app = env.app();
    fkey(&mut app, 12, KeyModifiers::SHIFT);
    assert!(matches!(app.dialog(), Some(Dialog::Form(_))));
    type_text(&mut app, "tester");
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "127.0.0.1");
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, &env.server.port.to_string());
    key(&mut app, KeyCode::Enter);
    assert!(
        pump_until(&mut app, WAIT, |a| a.active_panel().is_remote()
            && !a.sftp_busy()),
        "{:?}",
        message(&app)
    );
    assert!(names(&app, 0).contains(&"f.txt".to_string()));
}

#[test]
fn actions_that_do_not_work_on_hosts_are_refused() {
    let env = Env::new(None, false);
    fs::write(env.server.root.join("f.txt"), b"x").unwrap();
    fs::write(env.right.join("local.txt"), b"l").unwrap();
    let mut app = env.app();
    connect(&env, &mut app, "/");
    goto(&mut app, "f.txt");
    let tries: [(&str, Try); 7] = [
        (
            "Cannot edit",
            Box::new(|a| drop(fkey(a, 4, KeyModifiers::NONE))),
        ),
        ("Moving", Box::new(|a| drop(fkey(a, 6, KeyModifiers::NONE)))),
        (
            "Cannot copy within",
            Box::new(|a| drop(fkey(a, 5, KeyModifiers::SHIFT))),
        ),
        ("attributes", Box::new(|a| drop(ctrl(a, 'a')))),
        ("links", Box::new(|a| drop(fkey(a, 6, KeyModifiers::ALT)))),
        ("Find", Box::new(|a| drop(fkey(a, 7, KeyModifiers::ALT)))),
        (
            "not opened as folders",
            Box::new(|a| drop(press(a, KeyCode::PageDown, KeyModifiers::CONTROL))),
        ),
    ];
    for (needle, act) in tries {
        act(&mut app);
        let text = message(&app).unwrap_or_else(|| panic!("no refusal for {needle}"));
        assert!(text.contains(needle), "{needle}: {text}");
        key(&mut app, KeyCode::Esc);
    }
    key(&mut app, KeyCode::Tab);
    goto(&mut app, "local.txt");
    fkey(&mut app, 6, KeyModifiers::NONE);
    assert!(
        message(&app).unwrap().contains("Moving"),
        "move into a host"
    );
    key(&mut app, KeyCode::Esc);
    assert_eq!(fs::read(env.server.root.join("f.txt")).unwrap(), b"x");
    assert!(env.right.join("local.txt").exists());
}

#[test]
fn upload_download_mkdir_rename_and_delete_from_the_panels() {
    let env = Env::new(None, false);
    fs::write(env.left.join("up.txt"), b"uploaded").unwrap();
    fs::write(env.server.root.join("down.txt"), b"downloaded").unwrap();
    let mut app = env.app();
    key(&mut app, KeyCode::Tab);
    connect(&env, &mut app, "/");
    key(&mut app, KeyCode::Tab);

    goto(&mut app, "up.txt");
    fkey(&mut app, 5, KeyModifiers::NONE);
    match app.dialog() {
        Some(Dialog::Form(f)) => assert_eq!(f.text(0), "/"),
        other => panic!("{other:?}"),
    }
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| names(a, 1)
        .contains(&"up.txt".to_string())));
    assert_eq!(
        fs::read(env.server.root.join("up.txt")).unwrap(),
        b"uploaded"
    );

    key(&mut app, KeyCode::Tab);
    goto(&mut app, "down.txt");
    fkey(&mut app, 5, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |_| env
        .left
        .join("down.txt")
        .exists()));
    assert_eq!(fs::read(env.left.join("down.txt")).unwrap(), b"downloaded");

    fkey(&mut app, 7, KeyModifiers::NONE);
    type_text(&mut app, "made");
    key(&mut app, KeyCode::Enter);
    assert!(
        pump_until(&mut app, WAIT, |a| names(a, 1)
            .contains(&"made".to_string())),
        "{:?} {:?} {:?}",
        app.dialog(),
        app.message(),
        names(&app, 1)
    );
    assert!(env.server.root.join("made").is_dir());

    goto(&mut app, "down.txt");
    fkey(&mut app, 6, KeyModifiers::SHIFT);
    for _ in 0.."down.txt".len() {
        key(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "renamed.txt");
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| names(a, 1)
        .contains(&"renamed.txt".to_string())));
    assert!(!env.server.root.join("down.txt").exists());

    goto(&mut app, "made");
    fkey(&mut app, 8, KeyModifiers::NONE);
    match app.dialog() {
        Some(Dialog::Confirm(c)) => {
            assert!(c.danger && matches!(c.kind, ConfirmKind::RemoteDelete(_)));
        }
        other => panic!("{other:?}"),
    }
    key(&mut app, KeyCode::Enter);
    assert!(pump_until(&mut app, WAIT, |a| !names(a, 1)
        .contains(&"made".to_string())));
    assert!(!env.server.root.join("made").exists());
    let _ = &env.dir;
}

#[test]
fn esc_cancels_a_slow_listing() {
    let env = Env::new(None, false);
    fs::create_dir(env.server.root.join("slow")).unwrap();
    let mut app = env.app();
    connect(&env, &mut app, "/");
    env.server
        .controls
        .stall_lists
        .store(true, Ordering::SeqCst);
    goto(&mut app, "slow");
    key(&mut app, KeyCode::Enter);
    assert!(app.sftp_busy());
    key(&mut app, KeyCode::Esc);
    assert!(!app.sftp_busy());
    env.server
        .controls
        .stall_lists
        .store(false, Ordering::SeqCst);
    pump_until(&mut app, Duration::from_millis(300), |_| false);
    assert_eq!(app.active_panel().location().to_string(), env.url("/"));
}

#[test]
fn a_bad_address_is_reported() {
    let env = Env::new(None, false);
    let mut app = env.app();
    command(&mut app, "sftp://user@-bad");
    assert!(message(&app).is_some());
    key(&mut app, KeyCode::Esc);
    command(&mut app, "sftp://127.0.0.1:1/");
    assert!(pump_until(&mut app, WAIT, |a| message(a).is_some()));
    assert!(
        message(&app).unwrap().contains("Cannot open"),
        "{:?}",
        message(&app)
    );
}
