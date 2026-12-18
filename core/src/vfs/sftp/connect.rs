//! Opening a connection: TCP, the SSH handshake with host-key
//! verification, authentication and the SFTP subsystem.

use super::backend::SftpBackend;
use super::known_hosts::{self, HostKeyStatus};
use super::{Answer, Prompter, Question, SftpHost, SftpUrl, SshSettings, rt, ssh_config};
use crate::vfs::{VPath, cancelled_error};
use russh::client;
use russh::keys::{HashAlg, PrivateKey, PublicKey, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Where to connect, with the config applied.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    /// The account as shown and cached.
    pub host: SftpHost,
    /// The name to resolve and to look up in known_hosts.
    pub addr: String,
    /// Keys from `IdentityFile`, then the defaults.
    pub keys: Vec<PathBuf>,
}

/// How the last authentication succeeded, for reconnecting without
/// asking again where possible.
#[derive(Clone)]
pub(crate) enum AuthMemo {
    /// No authentication was needed.
    None,
    /// The ssh-agent.
    Agent,
    /// A private key, kept decrypted in memory for the connection's life.
    Key(Arc<PrivateKey>),
    /// A password or keyboard-interactive answers (asked again).
    Typed,
}

/// A live connection.
pub(crate) struct Conn {
    pub handle: client::Handle<Client>,
    pub sftp: Arc<SftpSession>,
}

/// What the host-key check decided.
#[derive(Debug, Clone)]
enum Verdict {
    Accepted(PublicKey),
    Unknown(PublicKey),
    Refused(String),
}

/// The russh client callbacks: only the host-key check.
pub(crate) struct Client {
    known: String,
    addr: String,
    port: u16,
    /// On reconnect: the key accepted at first connect.
    expect: Option<PublicKey>,
    /// Accept an unknown key equal to `expect` (no known_hosts file).
    session_trust: bool,
    verdict: Arc<Mutex<Option<Verdict>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let verdict = match presented {
            PublicKeyOrCertificate::Certificate(_) => Verdict::Refused(
                "the server presented a host certificate; certificates are not supported".into(),
            ),
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                let status = known_hosts::check(&self.known, &self.addr, self.port, key);
                let pinned_ok = self
                    .expect
                    .as_ref()
                    .is_none_or(|e| e.key_data() == key.key_data());
                match status {
                    _ if !pinned_ok => Verdict::Refused(changed_message(
                        &self.addr,
                        self.port,
                        key,
                        "it differs from the key accepted when this session connected",
                    )),
                    HostKeyStatus::Known => Verdict::Accepted(key.clone()),
                    HostKeyStatus::Unknown if self.session_trust && self.expect.is_some() => {
                        Verdict::Accepted(key.clone())
                    }
                    HostKeyStatus::Unknown => Verdict::Unknown(key.clone()),
                    HostKeyStatus::Changed { lines } => {
                        let at = lines
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        Verdict::Refused(changed_message(
                            &self.addr,
                            self.port,
                            key,
                            &format!("known_hosts lists a different key (line {at})"),
                        ))
                    }
                    HostKeyStatus::Revoked { line } => Verdict::Refused(format!(
                        "The host key of {} is REVOKED in known_hosts (line {line}); \
                         farm refuses to connect.",
                        known_hosts::host_pattern(&self.addr, self.port)
                    )),
                }
            }
        };
        let ok = matches!(verdict, Verdict::Accepted(_));
        if let Ok(mut slot) = self.verdict.lock() {
            *slot = Some(verdict);
        }
        Ok(ok)
    }
}

fn changed_message(addr: &str, port: u16, key: &PublicKey, why: &str) -> String {
    format!(
        "WARNING: THE HOST KEY OF {} HAS CHANGED: {why}. Someone may be intercepting the \
         connection (man-in-the-middle), or the server was reinstalled. The server now \
         presents {} {}. farm refuses to connect; if the change is expected, remove the old \
         key (ssh-keygen -R {}) and connect again.",
        known_hosts::host_pattern(addr, port),
        key.algorithm().as_str(),
        key.fingerprint(HashAlg::Sha256),
        known_hosts::host_pattern(addr, port),
    )
}

/// Applies `~/.ssh/config` to an address as typed.
pub(crate) fn resolve(url: &SftpUrl, settings: &SshSettings) -> Target {
    let text = settings
        .config_file
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default();
    let cfg = ssh_config::parse_ssh_config(
        &text,
        &url.host,
        settings.home.as_deref(),
        &settings.local_user,
    );
    let user = url
        .user
        .clone()
        .or(cfg.user)
        .unwrap_or_else(|| settings.local_user.clone());
    let port = url.port.or(cfg.port).unwrap_or(22);
    let mut keys = cfg.identity_files;
    for k in &settings.default_keys {
        if !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    Target {
        host: SftpHost {
            user,
            host: url.host.clone(),
            port,
        },
        addr: cfg.host_name.unwrap_or_else(|| url.host.clone()),
        keys,
    }
}

/// The account `url` resolves to with `~/.ssh/config` applied.
pub fn resolve_host(url: &SftpUrl, settings: &SshSettings) -> SftpHost {
    resolve(url, settings).host
}

/// Outcome of one handshake attempt.
enum Shake {
    Done(client::Handle<Client>, PublicKey),
    Unknown(PublicKey),
}

/// The known_hosts text: empty when there is no file. Bytes that are not
/// UTF-8 are replaced (such lines simply match nothing). A file that
/// exists but cannot be read is an error: reading it as empty would turn
/// a changed key into an unknown one.
fn read_known(settings: &SshSettings) -> io::Result<String> {
    let Some(path) = &settings.known_hosts else {
        return Ok(String::new());
    };
    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!(
                "cannot read {}: {e}; not connecting without checking the host key",
                path.display()
            ),
        )),
    }
}

fn handshake(
    target: &Target,
    settings: &SshSettings,
    expect: Option<&PublicKey>,
    cancel: &AtomicBool,
) -> io::Result<Shake> {
    let known = read_known(settings)?;
    let mut config = client::Config {
        keepalive_interval: Some(settings.keepalive),
        keepalive_max: 3,
        inactivity_timeout: None,
        nodelay: true,
        ..client::Config::default()
    };
    let mut algs = known_hosts::known_algorithms(&known, &target.addr, target.host.port);
    for a in config.preferred.key.iter() {
        if !algs.contains(a) {
            algs.push(a.clone());
        }
    }
    config.preferred.key = algs.into();
    let verdict = Arc::new(Mutex::new(None));
    let client = Client {
        known,
        addr: target.addr.clone(),
        port: target.host.port,
        expect: expect.cloned(),
        session_trust: settings.known_hosts.is_none(),
        verdict: Arc::clone(&verdict),
    };
    let addr = (target.addr.clone(), target.host.port);
    let what = format!("connecting to {}", target.host);
    let result = rt::call(
        &what,
        async move { client::connect(Arc::new(config), addr, client).await },
        settings.connect_timeout,
        cancel,
    );
    let decided = verdict.lock().ok().and_then(|mut v| v.take());
    match (result, decided) {
        (Err(e), _) => Err(e),
        (Ok(Ok(handle)), Some(Verdict::Accepted(key))) => Ok(Shake::Done(handle, key)),
        (Ok(_), Some(Verdict::Unknown(key))) => Ok(Shake::Unknown(key)),
        (Ok(_), Some(Verdict::Refused(text))) => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, text))
        }
        (Ok(Err(e)), _) => Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("cannot connect to {}: {e}", target.host),
        )),
        (Ok(Ok(_)), _) => Err(io::Error::other("the server's host key was not checked")),
    }
}

/// The SSH handshake, asking the user about an unknown host key and
/// remembering it on yes. `expect` pins the key on reconnects.
fn verified_handshake(
    target: &Target,
    settings: &SshSettings,
    prompter: &dyn Prompter,
    expect: Option<&PublicKey>,
    cancel: &AtomicBool,
) -> io::Result<(client::Handle<Client>, PublicKey)> {
    match handshake(target, settings, expect, cancel)? {
        Shake::Done(h, k) => Ok((h, k)),
        Shake::Unknown(key) => {
            let question = Question::NewHost {
                host: target.host.clone(),
                key_type: key.algorithm().as_str().to_owned(),
                fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
            };
            match prompter.ask(question, cancel) {
                Answer::Yes => {}
                _ if is_set(cancel) => return Err(cancelled_error()),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!(
                            "the host key of {} was not accepted; not connected",
                            target.host
                        ),
                    ));
                }
            }
            if let Some(path) = &settings.known_hosts {
                known_hosts::append(path, &target.addr, target.host.port, &key).map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!("cannot add the host key to {}: {e}", path.display()),
                    )
                })?;
            }
            match handshake(target, settings, Some(&key), cancel)? {
                Shake::Done(h, k) => Ok((h, k)),
                Shake::Unknown(_) => Err(io::Error::other(
                    "the host key was saved but is still not recognised",
                )),
            }
        }
    }
}

pub(super) fn is_set(flag: &AtomicBool) -> bool {
    flag.load(std::sync::atomic::Ordering::Relaxed)
}

pub(super) type H = client::Handle<Client>;

/// Runs one step that needs the handle by value on the runtime.
pub(super) fn step<T, F, Fut>(
    what: &str,
    handle: H,
    settings: &SshSettings,
    cancel: &AtomicBool,
    f: F,
) -> io::Result<(H, T)>
where
    T: Send + 'static,
    F: FnOnce(H) -> Fut,
    Fut: std::future::Future<Output = (H, T)> + Send + 'static,
{
    rt::call(what, f(handle), settings.op_timeout, cancel)
}

/// Opens the SFTP subsystem on an authenticated connection.
fn open_sftp(h: H, settings: &SshSettings, cancel: &AtomicBool) -> io::Result<Conn> {
    let secs = settings.op_timeout.as_secs().max(1);
    let r = rt::call(
        "opening SFTP",
        async move {
            let ch = match h.channel_open_session().await {
                Ok(c) => c,
                Err(e) => return Err(e.to_string()),
            };
            if let Err(e) = ch.request_subsystem(true, "sftp").await {
                return Err(e.to_string());
            }
            match SftpSession::new(ch.into_stream()).await {
                Ok(s) => {
                    s.set_timeout(secs);
                    Ok((h, s))
                }
                Err(e) => Err(e.to_string()),
            }
        },
        settings.op_timeout,
        cancel,
    )?;
    match r {
        Ok((handle, sftp)) => Ok(Conn {
            handle,
            sftp: Arc::new(sftp),
        }),
        Err(e) => Err(io::Error::other(format!(
            "the server did not start SFTP: {e}"
        ))),
    }
}

/// Opens a fresh, authenticated SFTP connection.
pub(crate) fn open(
    target: &Target,
    settings: &SshSettings,
    prompter: &dyn Prompter,
    expect: Option<&PublicKey>,
    memo: Option<&AuthMemo>,
    cancel: &AtomicBool,
) -> io::Result<(Conn, PublicKey, AuthMemo)> {
    let (h, key) = verified_handshake(target, settings, prompter, expect, cancel)?;
    let (h, memo) = super::auth::authenticate(h, target, settings, prompter, memo, cancel)?;
    let conn = open_sftp(h, settings, cancel)?;
    Ok((conn, key, memo))
}

/// Connects to the host of `url` (applying `~/.ssh/config`), verifying
/// its host key and authenticating, asking `prompter` where needed.
/// Returns the connection and the folder to show: the URL's path, or the
/// remote home folder.
pub fn connect(
    url: &SftpUrl,
    settings: &SshSettings,
    prompter: Arc<dyn Prompter>,
    cancel: &AtomicBool,
) -> io::Result<(Arc<SftpBackend>, VPath)> {
    let target = resolve(url, settings);
    let (conn, key, memo) = open(&target, settings, &*prompter, None, None, cancel)?;
    let backend = Arc::new(SftpBackend::new(
        target,
        settings.clone(),
        prompter,
        key,
        memo,
        conn,
    ));
    let path = match &url.path {
        Some(p) => p.clone(),
        None => backend.home(cancel)?,
    };
    Ok((backend, path))
}
