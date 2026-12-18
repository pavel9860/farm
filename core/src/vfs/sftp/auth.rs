//! Authentication: the ssh-agent, key files (asking for passphrases),
//! keyboard-interactive and password, in that order, remembering what
//! worked for reconnecting.

use super::connect::{AuthMemo, H, Target, is_set, step};
use super::{Answer, Prompter, Question, SecretKind, SshSettings, is_file};
use crate::vfs::cancelled_error;
use russh::client::{AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Authentication state between methods.
struct Auth<'a> {
    target: &'a Target,
    settings: &'a SshSettings,
    prompter: &'a dyn Prompter,
    cancel: &'a AtomicBool,
    remaining: MethodSet,
    tried: Vec<String>,
}

fn rsa_hash(r: Result<Option<Option<HashAlg>>, russh::Error>) -> Option<HashAlg> {
    match r {
        Ok(Some(h)) => h,
        _ => Some(HashAlg::Sha256),
    }
}

impl Auth<'_> {
    fn user(&self) -> String {
        self.target.host.user.clone()
    }

    fn allows(&self, kind: MethodKind) -> bool {
        self.remaining.is_empty() || self.remaining.contains(&kind)
    }

    fn note(&mut self, result: &AuthResult) -> bool {
        match result {
            AuthResult::Success => true,
            AuthResult::Failure {
                remaining_methods, ..
            } => {
                self.remaining = remaining_methods.clone();
                false
            }
        }
    }

    fn none(&mut self, h: H) -> io::Result<(H, bool)> {
        let user = self.user();
        let (h, r) = step(
            "authenticating",
            h,
            self.settings,
            self.cancel,
            |mut h| async move {
                let r = h.authenticate_none(user).await;
                (h, r)
            },
        )?;
        let r = r.map_err(io::Error::other)?;
        Ok((h, self.note(&r)))
    }

    #[cfg(unix)]
    fn agent(&mut self, h: H) -> io::Result<(H, bool)> {
        use russh::keys::agent::AgentIdentity;
        use russh::keys::agent::client::AgentClient;
        let Some(sock) = self.settings.agent.clone() else {
            return Ok((h, false));
        };
        if !self.allows(MethodKind::PublicKey) {
            return Ok((h, false));
        }
        self.tried.push("ssh-agent".into());
        let user = self.user();
        let (h, (ok, remaining)) = step(
            "ssh-agent",
            h,
            self.settings,
            self.cancel,
            |mut h| async move {
                let mut remaining = None;
                let Ok(mut agent) = AgentClient::connect_uds(&sock).await else {
                    return (h, (false, remaining));
                };
                let ids = agent.request_identities().await.unwrap_or_default();
                for id in ids {
                    let AgentIdentity::PublicKey { key, .. } = id else {
                        continue;
                    };
                    let hash = if key.algorithm().is_rsa() {
                        rsa_hash(h.best_supported_rsa_hash().await)
                    } else {
                        None
                    };
                    match h
                        .authenticate_publickey_with(user.clone(), key, hash, &mut agent)
                        .await
                    {
                        Ok(AuthResult::Success) => return (h, (true, remaining)),
                        Ok(AuthResult::Failure {
                            remaining_methods, ..
                        }) => remaining = Some(remaining_methods),
                        Err(_) => {}
                    }
                }
                (h, (false, remaining))
            },
        )?;
        if let Some(r) = remaining {
            self.remaining = r;
        }
        Ok((h, ok))
    }

    #[cfg(not(unix))]
    fn agent(&mut self, h: H) -> io::Result<(H, bool)> {
        Ok((h, false))
    }

    fn with_key(&mut self, h: H, key: Arc<PrivateKey>) -> io::Result<(H, bool)> {
        let user = self.user();
        let (h, r) = step(
            "authenticating",
            h,
            self.settings,
            self.cancel,
            |mut h| async move {
                let hash = if key.algorithm().is_rsa() {
                    rsa_hash(h.best_supported_rsa_hash().await)
                } else {
                    None
                };
                let r = h
                    .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash))
                    .await;
                (h, r)
            },
        )?;
        let r = r.map_err(io::Error::other)?;
        Ok((h, self.note(&r)))
    }

    /// Loads a key file, asking for its passphrase when encrypted. `None`
    /// when it cannot be read or the user gave up.
    fn load_key(&mut self, path: &PathBuf) -> io::Result<Option<PrivateKey>> {
        let Ok(text) = fs::read_to_string(path) else {
            return Ok(None);
        };
        let text = super::Zeroizing::new(text);
        match russh::keys::decode_secret_key(&text, None) {
            Ok(k) => return Ok(Some(k)),
            Err(russh::keys::Error::KeyIsEncrypted) => {}
            Err(_) => return Ok(None),
        }
        for attempt in 0..3 {
            let prompt = if attempt == 0 {
                format!("Passphrase for {}:", path.display())
            } else {
                format!("Wrong passphrase. Passphrase for {}:", path.display())
            };
            let question = Question::Secret {
                host: self.target.host.clone(),
                kind: SecretKind::Passphrase(path.clone()),
                prompt,
                echo: false,
            };
            match self.prompter.ask(question, self.cancel) {
                Answer::Secret(pass) => {
                    if let Ok(k) = russh::keys::decode_secret_key(&text, Some(&pass)) {
                        return Ok(Some(k));
                    }
                }
                _ if is_set(self.cancel) => return Err(cancelled_error()),
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    fn keys(&mut self, mut h: H) -> io::Result<(H, Option<Arc<PrivateKey>>)> {
        let paths: Vec<PathBuf> = self
            .target
            .keys
            .iter()
            .filter(|p| is_file(p))
            .cloned()
            .collect();
        for path in paths {
            if !self.allows(MethodKind::PublicKey) {
                break;
            }
            let Some(key) = self.load_key(&path)? else {
                continue;
            };
            self.tried.push(format!("key {}", path.display()));
            let key = Arc::new(key);
            let (h2, ok) = self.with_key(h, Arc::clone(&key))?;
            h = h2;
            if ok {
                return Ok((h, Some(key)));
            }
        }
        Ok((h, None))
    }

    fn ask_secret(&mut self, kind: SecretKind, prompt: String, echo: bool) -> io::Result<String> {
        let question = Question::Secret {
            host: self.target.host.clone(),
            kind,
            prompt,
            echo,
        };
        match self.prompter.ask(question, self.cancel) {
            Answer::Secret(mut s) => Ok(std::mem::take(&mut *s)),
            _ => Err(cancelled_error()),
        }
    }

    fn interactive(&mut self, mut h: H) -> io::Result<(H, bool)> {
        if !self.remaining.contains(&MethodKind::KeyboardInteractive) {
            return Ok((h, false));
        }
        self.tried.push("keyboard-interactive".into());
        let user = self.user();
        let (h2, mut reply) = step(
            "authenticating",
            h,
            self.settings,
            self.cancel,
            |mut h| async move {
                let r = h.authenticate_keyboard_interactive_start(user, None).await;
                (h, r)
            },
        )?;
        h = h2;
        let mut rounds = 0;
        loop {
            match reply.map_err(io::Error::other)? {
                KeyboardInteractiveAuthResponse::Success => return Ok((h, true)),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods, ..
                } => {
                    self.remaining = remaining_methods;
                    return Ok((h, false));
                }
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name,
                    instructions,
                    prompts,
                } => {
                    rounds += 1;
                    if rounds > 10 {
                        return Ok((h, false));
                    }
                    let mut answers = Vec::with_capacity(prompts.len());
                    for p in prompts {
                        let kind = SecretKind::KeyboardInteractive {
                            name: name.clone(),
                            instructions: instructions.clone(),
                        };
                        answers.push(self.ask_secret(kind, p.prompt, p.echo)?);
                    }
                    let (h2, r) = step(
                        "authenticating",
                        h,
                        self.settings,
                        self.cancel,
                        |mut h| async move {
                            let r = h.authenticate_keyboard_interactive_respond(answers).await;
                            (h, r)
                        },
                    )?;
                    h = h2;
                    reply = r;
                }
            }
        }
    }

    fn password(&mut self, mut h: H) -> io::Result<(H, bool)> {
        if !self.remaining.contains(&MethodKind::Password) {
            return Ok((h, false));
        }
        self.tried.push("password".into());
        for attempt in 0..3 {
            let prompt = if attempt == 0 {
                format!("Password for {}:", self.target.host)
            } else {
                format!("Wrong password. Password for {}:", self.target.host)
            };
            let pw = self.ask_secret(SecretKind::Password, prompt, false)?;
            let user = self.user();
            let (h2, r) = step(
                "authenticating",
                h,
                self.settings,
                self.cancel,
                |mut h| async move {
                    let r = h.authenticate_password(user, pw).await;
                    (h, r)
                },
            )?;
            h = h2;
            let r = r.map_err(io::Error::other)?;
            if self.note(&r) {
                return Ok((h, true));
            }
            if !self.remaining.contains(&MethodKind::Password) {
                break;
            }
        }
        Ok((h, false))
    }
}

/// Authenticates on `h`, trying `memo`'s method first.
pub(super) fn authenticate(
    h: H,
    target: &Target,
    settings: &SshSettings,
    prompter: &dyn Prompter,
    memo: Option<&AuthMemo>,
    cancel: &AtomicBool,
) -> io::Result<(H, AuthMemo)> {
    let mut auth = Auth {
        target,
        settings,
        prompter,
        cancel,
        remaining: MethodSet::empty(),
        tried: Vec::new(),
    };
    let (mut h, ok) = auth.none(h)?;
    if ok {
        return Ok((h, AuthMemo::None));
    }
    match memo {
        Some(AuthMemo::Key(key)) => {
            let (h2, ok) = auth.with_key(h, Arc::clone(key))?;
            h = h2;
            if ok {
                return Ok((h, AuthMemo::Key(Arc::clone(key))));
            }
        }
        Some(AuthMemo::Agent) => {
            let (h2, ok) = auth.agent(h)?;
            h = h2;
            if ok {
                return Ok((h, AuthMemo::Agent));
            }
        }
        _ => {}
    }
    let (h2, ok) = auth.agent(h)?;
    h = h2;
    if ok {
        return Ok((h, AuthMemo::Agent));
    }
    let (h2, key) = auth.keys(h)?;
    h = h2;
    if let Some(key) = key {
        return Ok((h, AuthMemo::Key(key)));
    }
    let (h2, ok) = auth.interactive(h)?;
    h = h2;
    if ok {
        return Ok((h, AuthMemo::Typed));
    }
    let (h2, ok) = auth.password(h)?;
    h = h2;
    if ok {
        return Ok((h, AuthMemo::Typed));
    }
    drop(h);
    let tried = if auth.tried.is_empty() {
        "no usable method".to_owned()
    } else {
        auth.tried.join(", ")
    };
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("authentication failed for {} (tried: {tried})", target.host),
    ))
}
