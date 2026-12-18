//! Where the config file lives.
//!
//! `$FARM_CONFIG` names the file outright. Otherwise the per-platform
//! candidates are tried in order and the first existing one is used; when
//! none exists, the first candidate is where "Edit config" creates it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The operating-system conventions to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Linux and other Unix systems: XDG base directories.
    Unix,
    /// macOS: Application Support, then the XDG locations.
    MacOs,
    /// Windows: `%APPDATA%`.
    Windows,
}

impl Platform {
    /// The platform farm was built for.
    pub fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Unix
        }
    }
}

/// The resolved config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLocation {
    /// The file to read, or to create when it does not exist.
    pub path: PathBuf,
    /// Whether the file exists.
    pub exists: bool,
}

const DIR: &str = "farm";
const FILE: &str = "config.toml";

/// Candidate config files for `platform`, most preferred first. `env`
/// looks up environment variables; empty and relative directory values
/// are ignored.
pub fn candidates(platform: Platform, env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    if let Some(explicit) = env("FARM_CONFIG").filter(|v| !v.is_empty()) {
        return vec![PathBuf::from(explicit)];
    }
    let dir = |name: &str| env(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let mut dirs = Vec::new();
    match platform {
        Platform::Windows => {
            dirs.extend(dir("APPDATA"));
            dirs.extend(dir("USERPROFILE").map(|p| p.join("AppData").join("Roaming")));
        }
        Platform::Unix | Platform::MacOs => {
            let home = dir("HOME");
            dirs.extend(dir("XDG_CONFIG_HOME"));
            if platform == Platform::MacOs
                && let Some(home) = &home
            {
                dirs.push(home.join("Library").join("Application Support"));
            }
            dirs.extend(home.map(|h| h.join(".config")));
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let file = d.join(DIR).join(FILE);
        if !out.contains(&file) {
            out.push(file);
        }
    }
    out
}

/// The config file to use: the first candidate for which `exists` holds,
/// else the first candidate. `None` when no candidate can be formed (no
/// usable environment variables).
pub fn locate(
    platform: Platform,
    env: impl Fn(&str) -> Option<OsString>,
    exists: impl Fn(&Path) -> bool,
) -> Option<ConfigLocation> {
    let candidates = candidates(platform, env);
    if let Some(path) = candidates.iter().find(|p| exists(p)) {
        return Some(ConfigLocation {
            path: path.clone(),
            exists: true,
        });
    }
    candidates.into_iter().next().map(|path| ConfigLocation {
        path,
        exists: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    fn file(dir: &str) -> PathBuf {
        Path::new(dir).join("farm").join("config.toml")
    }

    #[test]
    fn farm_config_wins_everywhere() {
        let e = env(&[("FARM_CONFIG", "my.toml"), ("HOME", "/h")]);
        for p in [Platform::Unix, Platform::MacOs, Platform::Windows] {
            assert_eq!(candidates(p, &e), vec![PathBuf::from("my.toml")]);
        }
    }

    #[test]
    #[cfg(unix)]
    fn unix_prefers_xdg_then_home() {
        let e = env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        assert_eq!(
            candidates(Platform::Unix, e),
            vec![file("/x"), file("/h/.config")]
        );
        let e = env(&[("XDG_CONFIG_HOME", "relative"), ("HOME", "/h")]);
        assert_eq!(candidates(Platform::Unix, e), vec![file("/h/.config")]);
        let e = env(&[("FARM_CONFIG", ""), ("HOME", "/h")]);
        assert_eq!(candidates(Platform::Unix, e), vec![file("/h/.config")]);
        assert!(candidates(Platform::Unix, env(&[])).is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn macos_honours_application_support_and_dot_config() {
        let e = env(&[("HOME", "/Users/u")]);
        assert_eq!(
            candidates(Platform::MacOs, e),
            vec![
                file("/Users/u/Library/Application Support"),
                file("/Users/u/.config")
            ]
        );
    }

    #[test]
    #[cfg(unix)]
    fn locate_picks_the_first_existing_file() {
        let e = env(&[("HOME", "/Users/u")]);
        let found = locate(Platform::MacOs, &e, |p| p.starts_with("/Users/u/.config"));
        assert_eq!(
            found,
            Some(ConfigLocation {
                path: file("/Users/u/.config"),
                exists: true
            })
        );
        let missing = locate(Platform::MacOs, &e, |_| false);
        assert_eq!(
            missing,
            Some(ConfigLocation {
                path: file("/Users/u/Library/Application Support"),
                exists: false
            })
        );
        assert_eq!(locate(Platform::Unix, env(&[]), |_| true), None);
    }

    #[test]
    #[cfg(windows)]
    fn windows_uses_appdata_natively() {
        let e = env(&[("APPDATA", r"C:\Users\u\AppData\Roaming")]);
        assert_eq!(
            candidates(Platform::Windows, e),
            vec![file(r"C:\Users\u\AppData\Roaming")]
        );
    }

    #[test]
    #[cfg(unix)]
    fn windows_uses_appdata() {
        let e = env(&[("APPDATA", "/appdata"), ("USERPROFILE", "/profile")]);
        assert_eq!(
            candidates(Platform::Windows, e),
            vec![file("/appdata"), file("/profile/AppData/Roaming")]
        );
    }
}
