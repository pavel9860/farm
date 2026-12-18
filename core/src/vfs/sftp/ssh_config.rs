//! The part of `~/.ssh/config` farm understands: `Host` blocks with
//! `HostName`, `User`, `Port` and `IdentityFile`.
//!
//! As in OpenSSH, keywords are case-insensitive, the first value found
//! for a keyword wins (so put specific `Host` blocks first), and
//! `IdentityFile` lines accumulate. Lines before the first `Host` apply
//! to every host. `Host` patterns may use `*`, `?` and `!negation`.
//! `IdentityFile` expands `~`, `%d` (home), `%h` (host name), `%r`
//! (remote user), `%u` (local user) and `%%`.
//!
//! Not supported: `Match` blocks (skipped whole), `Include`,
//! `ProxyJump`/`ProxyCommand`, `HostKeyAlias`, `IdentitiesOnly`,
//! `CertificateFile` and every other keyword. They are ignored and
//! listed in [`HostConfig::unsupported`].

use std::path::{Path, PathBuf};

/// What the config says about one host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostConfig {
    /// The real host name to connect to.
    pub host_name: Option<String>,
    /// The remote user.
    pub user: Option<String>,
    /// The port.
    pub port: Option<u16>,
    /// Private key files to try, in order, with tokens expanded.
    pub identity_files: Vec<PathBuf>,
    /// Keywords that applied to this host but are not supported.
    pub unsupported: Vec<String>,
}

/// Whether `text` matches the glob `pattern` (`*`, `?`), case-insensitively.
fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Whether a `Host` line's patterns select `alias`: some pattern
/// matches and no negated one does.
pub(crate) fn patterns_match<'a>(patterns: impl IntoIterator<Item = &'a str>, alias: &str) -> bool {
    let mut hit = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if glob(neg, alias) {
                return false;
            }
        } else if glob(pat, alias) {
            hit = true;
        }
    }
    hit
}

/// Splits a config line into keyword and arguments (`key value`,
/// `key=value`, double-quoted arguments).
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let key = line[..end].to_ascii_lowercase();
    let mut rest = line[end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    args.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        args.push(cur);
    }
    Some((key, args))
}

/// Expands `~` and `%` tokens in an `IdentityFile` value.
fn expand(value: &str, home: Option<&Path>, host: &str, user: &str, local_user: &str) -> PathBuf {
    let home_s = home.map(|h| h.to_string_lossy().into_owned());
    let mut out = String::new();
    let mut rest = value;
    if let (Some(r), Some(h)) = (rest.strip_prefix("~/"), home_s.as_deref()) {
        out.push_str(h);
        out.push('/');
        rest = r;
    } else if let (true, Some(h)) = (rest == "~", home_s.as_deref()) {
        return PathBuf::from(h);
    }
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('d') => out.push_str(home_s.as_deref().unwrap_or("~")),
            Some('h') => out.push_str(host),
            Some('r') => out.push_str(user),
            Some('u') => out.push_str(local_user),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    PathBuf::from(out)
}

/// Reads the settings for `alias` from config text. `home` resolves `~`;
/// `local_user` is the local login name.
pub fn parse_ssh_config(
    text: &str,
    alias: &str,
    home: Option<&Path>,
    local_user: &str,
) -> HostConfig {
    let mut cfg = HostConfig::default();
    let mut raw_ids = Vec::new();
    let mut active = true;
    for line in text.lines() {
        let Some((key, args)) = split_line(line) else {
            continue;
        };
        match key.as_str() {
            "host" => {
                active = patterns_match(args.iter().map(String::as_str), alias);
                continue;
            }
            "match" => {
                active = false;
                if !cfg.unsupported.iter().any(|u| u == "match") {
                    cfg.unsupported.push("match".into());
                }
                continue;
            }
            _ => {}
        }
        if !active {
            continue;
        }
        let first = args.first().cloned();
        match key.as_str() {
            "hostname" => {
                if cfg.host_name.is_none() {
                    cfg.host_name = first;
                }
            }
            "user" => {
                if cfg.user.is_none() {
                    cfg.user = first;
                }
            }
            "port" => {
                if cfg.port.is_none() {
                    cfg.port = first.and_then(|p| p.parse().ok());
                }
            }
            "identityfile" => {
                if let Some(v) = first {
                    raw_ids.push(v);
                }
            }
            other => {
                if !cfg.unsupported.iter().any(|u| u == other) {
                    cfg.unsupported.push(other.to_owned());
                }
            }
        }
    }
    let host = cfg.host_name.clone().unwrap_or_else(|| alias.to_owned());
    let user = cfg.user.clone().unwrap_or_else(|| local_user.to_owned());
    cfg.identity_files = raw_ids
        .iter()
        .filter(|v| !v.eq_ignore_ascii_case("none"))
        .map(|v| expand(v, home, &host, &user, local_user))
        .collect();
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"
# global
IdentityFile ~/.ssh/global_key

Host web prod-*  !prod-db
    HostName web.example.com
    User deploy
    Port 2222
    IdentityFile ~/.ssh/%h_%r
    ProxyJump bastion

Host prod-db
  HostName=db.internal
  User = "db admin"

Match host foo
  User nobody

Host *
    User fallback
    Port 22
    IdentityFile "%d/keys/any key"
"#;

    fn parse(alias: &str) -> HostConfig {
        parse_ssh_config(FIXTURE, alias, Some(Path::new("/home/me")), "me")
    }

    #[test]
    fn first_value_wins_and_identity_files_accumulate() {
        let web = parse("web");
        assert_eq!(web.host_name.as_deref(), Some("web.example.com"));
        assert_eq!(web.user.as_deref(), Some("deploy"));
        assert_eq!(web.port, Some(2222));
        assert_eq!(
            web.identity_files,
            vec![
                PathBuf::from("/home/me/.ssh/global_key"),
                PathBuf::from("/home/me/.ssh/web.example.com_deploy"),
                PathBuf::from("/home/me/keys/any key"),
            ]
        );
        assert!(web.unsupported.contains(&"proxyjump".to_string()));
        assert!(web.unsupported.contains(&"match".to_string()));
    }

    #[test]
    fn wildcards_negation_equals_and_quotes() {
        let p1 = parse("prod-1");
        assert_eq!(p1.host_name.as_deref(), Some("web.example.com"));
        let db = parse("prod-db");
        assert_eq!(db.host_name.as_deref(), Some("db.internal"));
        assert_eq!(db.user.as_deref(), Some("db admin"));
        assert_eq!(db.port, Some(22));
        let other = parse("PLAIN");
        assert_eq!(other.host_name, None);
        assert_eq!(other.user.as_deref(), Some("fallback"));
        assert_eq!(other.port, Some(22));
    }

    #[test]
    fn matching_rules() {
        assert!(glob("*.example.com", "a.EXAMPLE.com"));
        assert!(glob("h?st", "host"));
        assert!(!glob("h?st", "hoost"));
        assert!(patterns_match(["*", "!x"], "y"));
        assert!(!patterns_match(["*", "!x"], "x"));
        assert!(!patterns_match(["!x"], "y"));
    }
}
