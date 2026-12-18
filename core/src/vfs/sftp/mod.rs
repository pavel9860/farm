//! SFTP: folders on remote hosts browsed like local ones.
//!
//! A connection runs on the shared SSH runtime thread (see `rt`) and is
//! used through the synchronous [`SftpBackend`]; every call has a timeout
//! and can be cancelled. One connection per host is kept by the
//! [`Vfs`](crate::vfs::Vfs) and reconnected when it drops.
//!
//! Connecting ([`connect`]) verifies the server's host key against
//! `known_hosts` (see [`known_hosts`]): an unknown key is shown to the
//! user through a [`Prompter`] and remembered only on an explicit yes; a
//! changed or revoked key is refused with no way around it. The user is
//! then authenticated with the ssh-agent, then private keys (the
//! `IdentityFile`s from `~/.ssh/config`, then `id_ed25519`, `id_ecdsa`,
//! `id_rsa`), then keyboard-interactive or password. Passphrases and
//! passwords are asked for through the [`Prompter`], held in
//! [`Zeroizing`] buffers and never stored; reconnecting after password
//! authentication asks again.

mod auth;
mod backend;
mod connect;
mod io;
pub mod known_hosts;
mod rt;
pub mod ssh_config;

pub use backend::SftpBackend;
pub use connect::{connect, resolve_host};
pub use io::{RemoteReader, RemoteWriter};
pub use known_hosts::HostKeyStatus;
pub use ssh_config::{HostConfig, parse_ssh_config};

use crate::vfs::VPath;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
pub use zeroize::Zeroizing;

/// A remote account: user, host (as typed, possibly a `~/.ssh/config`
/// alias) and port.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SftpHost {
    /// The remote user name.
    pub user: String,
    /// The host name, address or config alias.
    pub host: String,
    /// The TCP port.
    pub port: u16,
}

impl SftpHost {
    /// The host part as written in a URL: IPv6 addresses in brackets,
    /// the port only when it is not 22.
    fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == 22 {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

impl fmt::Display for SftpHost {
    /// `user@host` or `user@host:port`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.user, self.authority())
    }
}

/// An `sftp://[user@]host[:port][/path]` address as typed; what is left
/// out comes from `~/.ssh/config` or the defaults when connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpUrl {
    /// The user, if given.
    pub user: Option<String>,
    /// The host name, address or config alias.
    pub host: String,
    /// The port, if given.
    pub port: Option<u16>,
    /// The folder, if given; else the remote home folder.
    pub path: Option<VPath>,
}

impl SftpUrl {
    /// The address with `host`'s resolved user and port.
    pub fn resolved(host: &SftpHost, path: &VPath) -> String {
        format!("sftp://{host}{path}")
    }
}

impl fmt::Display for SftpUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sftp://")?;
        if let Some(u) = &self.user {
            write!(f, "{u}@")?;
        }
        if self.host.contains(':') {
            write!(f, "[{}]", self.host)?;
        } else {
            f.write_str(&self.host)?;
        }
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        if let Some(p) = &self.path {
            write!(f, "{p}")?;
        }
        Ok(())
    }
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%'))
}

/// A user name may contain `@` (`me@example.com@host` splits at the last
/// one, as OpenSSH does), but not `:`, which would make a typed
/// `user:password@host` send the password as part of the name.
fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| !c.is_control() && !c.is_whitespace() && !matches!(c, '/' | ':'))
}

/// Parses `sftp://[user@]host[:port][/path]`. `None` when `text` is not
/// an sftp address at all; an error message when it is malformed (bad
/// host or user, port not a number, a `..` in the path).
/// Percent-encoding is not decoded.
pub fn parse_sftp_url(text: &str) -> Option<Result<SftpUrl, String>> {
    let text = text.trim();
    let rest = text
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("sftp://"))
        .map(|_| &text[7..])?;
    Some(parse_rest(rest))
}

fn parse_rest(rest: &str) -> Result<SftpUrl, String> {
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], Some(&rest[at..])),
        None => (rest, None),
    };
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    if let Some(u) = user
        && !valid_user(u)
    {
        return Err(format!("invalid user name {u:?}"));
    }
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        let Some((h, after)) = inner.split_once(']') else {
            return Err("unclosed [ in the host".into());
        };
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or("junk after ]")?),
        };
        (h, port)
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    if !valid_host(host) {
        return Err(if host.is_empty() {
            "the address has no host".into()
        } else {
            format!("invalid host name {host:?}")
        });
    }
    let port = match port {
        None | Some("") => None,
        Some(p) => match p.parse::<u16>() {
            Ok(0) | Err(_) => return Err(format!("invalid port {p:?}")),
            Ok(n) => Some(n),
        },
    };
    let path = match path {
        None => None,
        Some(p) => Some(VPath::parse(p).ok_or_else(|| format!("invalid path {p:?}"))?),
    };
    Ok(SftpUrl {
        user: user.map(str::to_owned),
        host: host.to_owned(),
        port,
        path,
    })
}

/// Where SSH settings come from and how long to wait. Everything is
/// injectable so tests never touch the real `~/.ssh` or agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshSettings {
    /// The local home folder, for `~` in the config.
    pub home: Option<PathBuf>,
    /// The local login name (the default remote user).
    pub local_user: String,
    /// The ssh client config file, if any (`~/.ssh/config`).
    pub config_file: Option<PathBuf>,
    /// The known_hosts file (`~/.ssh/known_hosts`). Without one, a host
    /// key the user accepts is trusted for this run only.
    pub known_hosts: Option<PathBuf>,
    /// The ssh-agent socket (`$SSH_AUTH_SOCK`), if any.
    pub agent: Option<PathBuf>,
    /// The default private keys to try after the configured ones.
    pub default_keys: Vec<PathBuf>,
    /// Limit for opening the TCP connection and the SSH handshake.
    pub connect_timeout: Duration,
    /// Limit for each remote operation.
    pub op_timeout: Duration,
    /// Interval of keepalive messages; three unanswered ones close the
    /// connection.
    pub keepalive: Duration,
}

impl SshSettings {
    /// Settings that read nothing: no config, no known_hosts file, no
    /// agent, no default keys.
    pub fn isolated() -> SshSettings {
        SshSettings {
            home: None,
            local_user: String::new(),
            config_file: None,
            known_hosts: None,
            agent: None,
            default_keys: Vec::new(),
            connect_timeout: Duration::from_secs(20),
            op_timeout: Duration::from_secs(30),
            keepalive: Duration::from_secs(15),
        }
    }

    /// The user's own settings: `$HOME/.ssh/{config,known_hosts,id_*}`,
    /// `$SSH_AUTH_SOCK`, `$USER`.
    pub fn from_env() -> SshSettings {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let ssh = home.as_deref().map(|h| h.join(".ssh"));
        let local_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        let keys = ["id_ed25519", "id_ecdsa", "id_rsa"];
        SshSettings {
            config_file: ssh.as_deref().map(|s| s.join("config")),
            known_hosts: ssh.as_deref().map(|s| s.join("known_hosts")),
            agent: std::env::var_os("SSH_AUTH_SOCK")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty()),
            default_keys: ssh
                .as_deref()
                .map(|s| keys.iter().map(|k| s.join(k)).collect())
                .unwrap_or_default(),
            home,
            local_user,
            ..SshSettings::isolated()
        }
    }
}

/// What a secret is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretKind {
    /// The account password.
    Password,
    /// The passphrase of the private key file.
    Passphrase(PathBuf),
    /// A keyboard-interactive prompt from the server.
    KeyboardInteractive {
        /// The server's name for the exchange (may be empty).
        name: String,
        /// The server's instructions (may be empty).
        instructions: String,
    },
}

/// A question the connection needs the user to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// The host's key is not in known_hosts: trust it?
    NewHost {
        /// The host being connected to.
        host: SftpHost,
        /// The key type, e.g. `ssh-ed25519`.
        key_type: String,
        /// `SHA256:…` fingerprint.
        fingerprint: String,
    },
    /// A secret to type: never echoed, never stored.
    Secret {
        /// The host being connected to.
        host: SftpHost,
        /// What it is for.
        kind: SecretKind,
        /// The prompt to show.
        prompt: String,
        /// Whether the answer may be shown while typed (some
        /// keyboard-interactive prompts ask for non-secret text).
        echo: bool,
    },
}

/// The answer to a [`Question`].
pub enum Answer {
    /// Yes to [`Question::NewHost`].
    Yes,
    /// No to [`Question::NewHost`].
    No,
    /// The typed secret.
    Secret(Zeroizing<String>),
    /// The user dismissed the question.
    Cancel,
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Answer::Yes => "Yes",
            Answer::No => "No",
            Answer::Secret(_) => "Secret(..)",
            Answer::Cancel => "Cancel",
        })
    }
}

/// Asks the user questions on behalf of a connection. Called from worker
/// threads; blocks until answered, returning [`Answer::Cancel`] once
/// `cancel` is set.
pub trait Prompter: Send + Sync {
    /// Asks `question`.
    fn ask(&self, question: Question, cancel: &AtomicBool) -> Answer;
}

/// A prompter that declines everything; for connections that must not
/// ask (background jobs after the session is gone).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPrompts;

impl Prompter for NoPrompts {
    fn ask(&self, _: Question, _: &AtomicBool) -> Answer {
        Answer::Cancel
    }
}

/// Joins a remote absolute path for `path`.
pub(crate) fn remote_path(path: &VPath) -> String {
    format!("/{}", path.as_str())
}

/// Whether `path` names a regular file readable as a key.
pub(crate) fn is_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_parse() {
        let u = parse_sftp_url("sftp://me@example.com:2222/srv/www")
            .unwrap()
            .unwrap();
        assert_eq!(u.user.as_deref(), Some("me"));
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, Some(2222));
        assert_eq!(u.path, VPath::parse("/srv/www"));
        assert_eq!(u.to_string(), "sftp://me@example.com:2222/srv/www");
        let u = parse_sftp_url("SFTP://host").unwrap().unwrap();
        assert_eq!((u.user, u.port, u.path), (None, None, None));
        let u = parse_sftp_url("sftp://a@[::1]:22/").unwrap().unwrap();
        assert_eq!(u.host, "::1");
        assert_eq!(u.path, Some(VPath::root()));
        assert!(parse_sftp_url("/home/x").is_none());
        assert!(parse_sftp_url("sftp://").unwrap().is_err());
        assert!(parse_sftp_url("sftp://h:99999/").unwrap().is_err());
        assert!(parse_sftp_url("sftp://h/a/../b").unwrap().is_err());
        assert!(parse_sftp_url("sftp://bad host/").unwrap().is_err());
        assert!(parse_sftp_url("sftp://-oProxy=x/").unwrap().is_err());
        assert!(parse_sftp_url("sftp://u:secret@h/").unwrap().is_err());
        assert!(parse_sftp_url("sftp://-u@h/").unwrap().is_err());
        assert!(parse_sftp_url("sftp://u\n@h/").unwrap().is_err());
    }

    #[test]
    fn user_names_with_at_signs_round_trip() {
        let u = parse_sftp_url("sftp://me@example.com@files.example.net:2222/in")
            .unwrap()
            .unwrap();
        assert_eq!(u.user.as_deref(), Some("me@example.com"));
        assert_eq!(u.host, "files.example.net");
        let host = SftpHost {
            user: "me@example.com".into(),
            host: "files.example.net".into(),
            port: 2222,
        };
        let text = SftpUrl::resolved(&host, &VPath::parse("/in").unwrap());
        assert_eq!(parse_sftp_url(&text).unwrap().unwrap(), u);
    }

    #[test]
    fn hosts_display() {
        let h = SftpHost {
            user: "u".into(),
            host: "h".into(),
            port: 22,
        };
        assert_eq!(h.to_string(), "u@h");
        assert_eq!(
            SftpUrl::resolved(&h, &VPath::parse("/a").unwrap()),
            "sftp://u@h/a"
        );
        let h6 = SftpHost {
            user: "u".into(),
            host: "::1".into(),
            port: 2200,
        };
        assert_eq!(h6.to_string(), "u@[::1]:2200");
    }
}
