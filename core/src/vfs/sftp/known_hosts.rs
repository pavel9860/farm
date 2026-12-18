//! `known_hosts`: checking a server's host key and remembering new ones.
//!
//! Lines are `[marker] patterns key-type base64-key [comment]`. Patterns
//! are comma-separated host names, `[host]:port` for ports other than 22,
//! `*`/`?` wildcards, `!negations`, or hashed `|1|salt|hmac-sha1` names.
//! A line marked `@revoked` makes its key refused for the hosts it
//! matches. `@cert-authority` lines are not supported and ignored (a
//! server presenting a certificate is refused elsewhere).
//!
//! The check is stricter than OpenSSH's: if any key is known for the host
//! and none equals the presented one, the host key counts as changed,
//! even when the known keys are of another type. Connections ask for the
//! known key types first (see [`known_algorithms`]), so this only refuses
//! a server that no longer offers the remembered key.

use super::ssh_config::patterns_match;
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::{Algorithm, PublicKey};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// The verdict on a presented host key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// The key is listed for the host.
    Known,
    /// Nothing is listed for the host.
    Unknown,
    /// Other keys are listed for the host (line numbers, 1-based).
    Changed {
        /// Lines listing keys for the host.
        lines: Vec<usize>,
    },
    /// The key is marked `@revoked` (1-based line number).
    Revoked {
        /// The line that revokes it.
        line: usize,
    },
}

/// The name a host is listed under: `host`, or `[host]:port` when the
/// port is not 22, in lower case (as OpenSSH lists and hashes names, so a
/// name typed in capitals finds its entry).
pub fn host_pattern(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

/// Whether `host` can be written as a known_hosts name without being read
/// back as something else: a list (`,`), a wildcard, a negation, a hash,
/// a marker, a comment or several fields.
fn listable(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with(['|', '@', '#', '!', '['])
        && !host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | '*' | '?'))
}

/// Whether one pattern entry (plain, wildcard or hashed) names `name`.
fn hashed_match(entry: &str, name: &str) -> bool {
    let Some(rest) = entry.strip_prefix("|1|") else {
        return false;
    };
    let Some((salt, hash)) = rest.split_once('|') else {
        return false;
    };
    let decode = |s: &str| data_encoding::BASE64.decode(s.as_bytes()).ok();
    let (Some(salt), Some(hash)) = (decode(salt), decode(hash)) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<sha1_11::Sha1>::new_from_slice(&salt) else {
        return false;
    };
    mac.update(name.as_bytes());
    mac.verify_slice(&hash).is_ok()
}

fn names_match(field: &str, name: &str) -> bool {
    let entries: Vec<&str> = field.split(',').filter(|e| !e.is_empty()).collect();
    if entries.iter().any(|e| e.starts_with("|1|")) {
        return entries.iter().any(|e| hashed_match(e, name));
    }
    patterns_match(entries.iter().copied(), name)
}

/// One parsed line.
struct Entry {
    line: usize,
    revoked: bool,
    key: PublicKey,
}

/// The lines whose patterns name the host, skipping malformed lines and
/// `@cert-authority` lines.
fn entries_for(text: &str, host: &str, port: u16) -> Vec<Entry> {
    let name = host_pattern(host, port);
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(mut first) = fields.next() else {
            continue;
        };
        let mut revoked = false;
        if first.starts_with('@') {
            match first {
                "@revoked" => revoked = true,
                _ => continue,
            }
            let Some(next) = fields.next() else { continue };
            first = next;
        }
        let (Some(kind), Some(blob)) = (fields.next(), fields.next()) else {
            continue;
        };
        if !names_match(first, &name) {
            continue;
        }
        let Ok(key) = PublicKey::from_openssh(&format!("{kind} {blob}")) else {
            continue;
        };
        out.push(Entry {
            line: i + 1,
            revoked,
            key,
        });
    }
    out
}

/// Checks `key` presented by `host`:`port` against known_hosts text.
pub fn check(text: &str, host: &str, port: u16, key: &PublicKey) -> HostKeyStatus {
    let entries = entries_for(text, host, port);
    if let Some(e) = entries
        .iter()
        .find(|e| e.revoked && e.key.key_data() == key.key_data())
    {
        return HostKeyStatus::Revoked { line: e.line };
    }
    let listed: Vec<&Entry> = entries.iter().filter(|e| !e.revoked).collect();
    if listed.iter().any(|e| e.key.key_data() == key.key_data()) {
        return HostKeyStatus::Known;
    }
    if listed.is_empty() {
        HostKeyStatus::Unknown
    } else {
        HostKeyStatus::Changed {
            lines: listed.iter().map(|e| e.line).collect(),
        }
    }
}

/// The host-key algorithms listed for the host, to ask the server for
/// first. RSA keys expand to the SHA-2 and SHA-1 signature variants.
pub fn known_algorithms(text: &str, host: &str, port: u16) -> Vec<Algorithm> {
    let mut out: Vec<Algorithm> = Vec::new();
    for e in entries_for(text, host, port) {
        if e.revoked {
            continue;
        }
        let algs = match e.key.algorithm() {
            Algorithm::Rsa { .. } => vec![
                Algorithm::Rsa {
                    hash: Some(russh::keys::HashAlg::Sha512),
                },
                Algorithm::Rsa {
                    hash: Some(russh::keys::HashAlg::Sha256),
                },
                Algorithm::Rsa { hash: None },
            ],
            other => vec![other],
        };
        for a in algs {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
}

/// The line that remembers `key` for the host (plain, not hashed).
pub fn entry_line(host: &str, port: u16, key: &PublicKey) -> io::Result<String> {
    if !listable(host) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{host:?} cannot be written to known_hosts as a host name"),
        ));
    }
    let mut plain = key.clone();
    plain.set_comment("");
    let text = plain.to_openssh().map_err(io::Error::other)?;
    Ok(format!("{} {}", host_pattern(host, port), text.trim()))
}

/// Appends the entry for `key` to the known_hosts file at `path`,
/// atomically: the new contents are written to a temporary file next to
/// it (resolving a symbolic link first) that replaces the old file only
/// when complete. The file and its folder are created (0600 / 0700) when
/// missing; an existing file keeps its permissions.
pub fn append(path: &Path, host: &str, port: u16, key: &PublicKey) -> io::Result<()> {
    let line = entry_line(host, port, key)?;
    let real = match fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(e),
    };
    let dir = real
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    if !dir.exists() {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&dir)?;
    }
    let mut contents = match fs::read(&real) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    if !contents.is_empty() && !contents.ends_with(b"\n") {
        contents.push(b'\n');
    }
    contents.extend_from_slice(line.as_bytes());
    contents.push(b'\n');
    let mut tmp = tempfile::Builder::new()
        .prefix(".known_hosts.farm-")
        .tempfile_in(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&real)
            .map(|m| m.permissions().mode() & 0o7777)
            .unwrap_or(0o600);
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(mode))?;
    }
    tmp.write_all(&contents)?;
    tmp.as_file().sync_all()?;
    tmp.persist(&real).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    const ED2: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN796jTiQfZfG1KaT0PtFDJ/XFSqti";

    fn key(s: &str) -> PublicKey {
        PublicKey::from_openssh(s).unwrap()
    }

    fn hashed(name: &str, salt: &[u8]) -> String {
        let mut mac = Hmac::<sha1_11::Sha1>::new_from_slice(salt).unwrap();
        mac.update(name.as_bytes());
        let hash = mac.finalize().into_bytes();
        format!(
            "|1|{}|{}",
            data_encoding::BASE64.encode(salt),
            data_encoding::BASE64.encode(&hash)
        )
    }

    #[test]
    fn plain_and_port_entries() {
        let text = format!("example.com,10.0.0.1 {ED}\n[example.com]:2222 {ED2} c\n");
        assert_eq!(
            check(&text, "example.com", 22, &key(ED)),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&text, "example.com", 22, &key(ED2)),
            HostKeyStatus::Changed { lines: vec![1] }
        );
        assert_eq!(
            check(&text, "example.com", 2222, &key(ED2)),
            HostKeyStatus::Known
        );
        assert_eq!(check(&text, "other", 22, &key(ED)), HostKeyStatus::Unknown);
        assert_eq!(check(&text, "10.0.0.1", 22, &key(ED)), HostKeyStatus::Known);
    }

    #[test]
    fn hashed_entries() {
        let text = format!(
            "{} {ED}\n{} {ED2}\n",
            hashed("example.com", b"0123456789abcdefghij"),
            hashed("[example.com]:2222", b"salt-salt-salt-salt!")
        );
        assert_eq!(
            check(&text, "example.com", 22, &key(ED)),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&text, "example.com", 2222, &key(ED2)),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&text, "example.com", 2222, &key(ED)),
            HostKeyStatus::Changed { lines: vec![2] }
        );
        assert_eq!(
            check(&text, "example.org", 22, &key(ED)),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn revoked_wildcards_and_junk() {
        let text = format!(
            "# comment\n\ngarbage line\n@cert-authority *.example.com {ED2}\n\
             @revoked * {ED2}\n*.example.com,!bad.example.com {ED}\n"
        );
        assert_eq!(
            check(&text, "a.example.com", 22, &key(ED2)),
            HostKeyStatus::Revoked { line: 5 }
        );
        assert_eq!(
            check(&text, "a.example.com", 22, &key(ED)),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&text, "bad.example.com", 22, &key(ED)),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn host_names_match_in_any_case() {
        let text = format!(
            "{} {ED}\nPlain.Example.ORG {ED}\n",
            hashed("example.com", b"0123456789abcdefghij")
        );
        assert_eq!(
            check(&text, "Example.COM", 22, &key(ED2)),
            HostKeyStatus::Changed { lines: vec![1] }
        );
        assert_eq!(
            check(&text, "EXAMPLE.com", 22, &key(ED)),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&text, "plain.example.org", 22, &key(ED2)),
            HostKeyStatus::Changed { lines: vec![2] }
        );
        assert!(
            entry_line("Host.Example", 22, &key(ED))
                .unwrap()
                .starts_with("host.example ssh-ed25519 ")
        );
    }

    #[test]
    fn names_that_would_be_patterns_are_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        for bad in [
            "good.com,evil.com",
            "*",
            "a b",
            "h?st",
            "!x",
            "|1|x",
            "@revoked",
            "#c",
            "a\nb",
            "",
        ] {
            assert!(append(&path, bad, 22, &key(ED)).is_err(), "{bad:?}");
        }
        assert!(!path.exists());
    }

    #[test]
    fn known_algorithms_list_rsa_variants() {
        let text = format!("h {ED}\n");
        assert_eq!(known_algorithms(&text, "h", 22), vec![Algorithm::Ed25519]);
        assert!(known_algorithms(&text, "x", 22).is_empty());
    }

    #[test]
    fn append_is_atomic_and_keeps_old_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/known_hosts");
        append(&path, "h", 2200, &key(ED)).unwrap();
        append(&path, "g", 22, &key(ED2)).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(check(&text, "h", 2200, &key(ED)), HostKeyStatus::Known);
        assert_eq!(check(&text, "g", 22, &key(ED2)), HostKeyStatus::Known);
        assert_eq!(text.lines().count(), 2);
        assert!(text.starts_with("[h]:2200 ssh-ed25519 "));
        let leftovers = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
