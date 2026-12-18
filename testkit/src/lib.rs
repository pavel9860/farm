//! An SSH server with an SFTP subsystem for farm's tests: listens on
//! 127.0.0.1 at a random port, serves a temporary folder, uses keys
//! generated on the spot, and never touches the real `~/.ssh`.

mod fs;

use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A fresh Ed25519 key.
pub fn gen_key() -> PrivateKey {
    let mut rng = russh::keys::key::safe_rng();
    PrivateKey::random(&mut rng, Algorithm::Ed25519).expect("key generation")
}

/// Writes `key` in OpenSSH format to `path` (mode 0600), encrypted with
/// `passphrase` when given.
pub fn write_key(path: &Path, key: &PrivateKey, passphrase: Option<&str>) {
    let key = match passphrase {
        Some(p) => {
            let mut rng = russh::keys::key::safe_rng();
            key.encrypt(&mut rng, p).expect("encrypt key")
        }
        None => key.clone(),
    };
    let text = key.to_openssh(LineEnding::LF).expect("encode key");
    std::fs::write(path, text.as_bytes()).expect("write key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// How the server behaves.
#[derive(Clone, Default)]
pub struct Options {
    /// Accepted password, if password authentication is offered.
    pub password: Option<String>,
    /// Answer accepted by a one-question keyboard-interactive exchange.
    pub interactive: Option<String>,
    /// Public keys accepted for public-key authentication.
    pub client_keys: Vec<PublicKey>,
    /// Advertise and serve posix-rename@openssh.com.
    pub posix_rename: bool,
    /// Advertise and serve hardlink@openssh.com.
    pub hardlink: bool,
    /// Plain renames replace an existing target (POSIX `rename(2)`), as
    /// some servers do, instead of failing as OpenSSH's does.
    pub clobbering_rename: bool,
    /// Pause before answering each read and write request.
    pub io_delay: Duration,
    /// The host key (generated when `None`).
    pub host_key: Option<PrivateKey>,
}

/// Switches shared between the test and the running server.
#[derive(Default)]
pub struct Controls {
    /// While set, read and write requests are never answered.
    pub stall: AtomicBool,
    /// While set, directory listings are never answered.
    pub stall_lists: AtomicBool,
    /// Sessions accepted so far.
    pub sessions: AtomicUsize,
    /// Successful authentications so far.
    pub logins: AtomicUsize,
    /// A file (path relative to the root, contents) created just before
    /// the next rename or hardlink request is handled: another client
    /// racing the one under test.
    pub race_create: Mutex<Option<(String, Vec<u8>)>>,
}

/// A running server; stops when dropped.
pub struct TestServer {
    /// The port on 127.0.0.1.
    pub port: u16,
    /// The folder served as `/`.
    pub root: PathBuf,
    /// The server's host key.
    pub host_key: PublicKey,
    /// Shared switches and counters.
    pub controls: Arc<Controls>,
    handles: Arc<Mutex<Vec<server::Handle>>>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    _root: tempfile::TempDir,
}

struct ServerHandler {
    opts: Options,
    root: PathBuf,
    controls: Arc<Controls>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl server::Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(self.reject())
    }

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        if self.opts.password.as_deref() == Some(password) {
            self.controls.logins.fetch_add(1, Ordering::SeqCst);
            return Ok(Auth::Accept);
        }
        Ok(self.reject())
    }

    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        offer: server::PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        let ok = self
            .opts
            .client_keys
            .iter()
            .any(|k| k.key_data() == offer.public_key.key_data());
        Ok(if ok { Auth::Accept } else { self.reject() })
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let ok = self
            .opts
            .client_keys
            .iter()
            .any(|k| k.key_data() == key.public_key.key_data());
        if ok {
            self.controls.logins.fetch_add(1, Ordering::SeqCst);
            return Ok(Auth::Accept);
        }
        Ok(self.reject())
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(expected) = self.opts.interactive.clone() else {
            return Ok(self.reject());
        };
        match response {
            None => Ok(Auth::Partial {
                name: "farm-test".into(),
                instructions: "answer the question".into(),
                prompts: vec![("Code: ".into(), false)].into(),
            }),
            Some(mut r) => {
                let given = r.next().map(|b| b.to_vec()).unwrap_or_default();
                if given == expected.as_bytes() {
                    self.controls.logins.fetch_add(1, Ordering::SeqCst);
                    Ok(Auth::Accept)
                } else {
                    Ok(self.reject())
                }
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&channel)) {
            ("sftp", Some(ch)) => {
                session.channel_success(channel)?;
                let handler = fs::FsHandler::new(
                    self.root.clone(),
                    fs::Features {
                        posix_rename: self.opts.posix_rename,
                        hardlink: self.opts.hardlink,
                        clobbering_rename: self.opts.clobbering_rename,
                    },
                    self.opts.io_delay,
                    Arc::clone(&self.controls),
                );
                russh_sftp::server::run(ch.into_stream(), handler).await;
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }
}

impl ServerHandler {
    fn methods(&self) -> MethodSet {
        let mut m = Vec::new();
        if !self.opts.client_keys.is_empty() {
            m.push(MethodKind::PublicKey);
        }
        if self.opts.interactive.is_some() {
            m.push(MethodKind::KeyboardInteractive);
        }
        if self.opts.password.is_some() {
            m.push(MethodKind::Password);
        }
        MethodSet::from(&m[..])
    }

    fn reject(&self) -> Auth {
        Auth::Reject {
            proceed_with_methods: Some(self.methods()),
            partial_success: false,
        }
    }
}

impl TestServer {
    /// Starts a server on its own thread.
    pub fn start(opts: Options) -> TestServer {
        let root_dir = tempfile::tempdir().expect("server root");
        let root = root_dir.path().to_path_buf();
        let key = opts.host_key.clone().unwrap_or_else(gen_key);
        let host_key = key.public_key().clone();
        let controls = Arc::new(Controls::default());
        let handles = Arc::new(Mutex::new(Vec::new()));
        let (port_tx, port_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let config = Arc::new(server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            inactivity_timeout: None,
            methods: MethodSet::from(
                &[
                    MethodKind::PublicKey,
                    MethodKind::Password,
                    MethodKind::KeyboardInteractive,
                ][..],
            ),
            ..server::Config::default()
        });
        let (c2, h2, r2) = (Arc::clone(&controls), Arc::clone(&handles), root.clone());
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("server runtime");
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                port_tx.send(listener.local_addr().unwrap().port()).unwrap();
                let accept = async {
                    loop {
                        let Ok((tcp, _)) = listener.accept().await else {
                            continue;
                        };
                        c2.sessions.fetch_add(1, Ordering::SeqCst);
                        let handler = ServerHandler {
                            opts: opts.clone(),
                            root: r2.clone(),
                            controls: Arc::clone(&c2),
                            channels: HashMap::new(),
                        };
                        let config = Arc::clone(&config);
                        let h3 = Arc::clone(&h2);
                        tokio::spawn(async move {
                            if let Ok(running) = server::run_stream(config, tcp, handler).await {
                                h3.lock().unwrap().push(running.handle());
                                let _ = running.await;
                            }
                        });
                    }
                };
                tokio::select! {
                    _ = accept => {}
                    _ = stop_rx => {}
                }
            });
        });
        let port = port_rx.recv().expect("server port");
        TestServer {
            port,
            root,
            host_key,
            controls,
            handles,
            stop: Some(stop_tx),
            _root: root_dir,
        }
    }

    /// Closes every open session from the server side.
    pub fn drop_connections(&self) {
        let handles: Vec<server::Handle> = std::mem::take(&mut *self.handles.lock().unwrap());
        for h in handles {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async {
                    let _ = h
                        .disconnect(
                            russh::Disconnect::ByApplication,
                            "dropped by the test".into(),
                            "en".into(),
                        )
                        .await;
                });
                let _ = tx.send(());
            });
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
    }

    /// The `known_hosts` line for this server.
    pub fn known_hosts_line(&self) -> String {
        format!(
            "[127.0.0.1]:{} {}",
            self.port,
            self.host_key.to_openssh().unwrap()
        )
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.drop_connections();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
