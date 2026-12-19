//! Protected folders: operations farm itself starts that would delete,
//! trash or move away something it should never lose.
//!
//! A path is refused when it is, contains or lies inside a protected
//! folder. The user's home folder, its parents and the filesystem root are
//! always protected: `rm -rf ~/` style slips are the reported cause of
//! whole-home losses. This guards farm's own jobs only; it cannot stop
//! other programs.

use crate::jobs::JobSpec;
use crate::panel::normalize_lexically;
use std::path::{Path, PathBuf};

/// The set of protected folders.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    /// Folders from `[safety] protect`: nothing at or below them may go.
    tree: Vec<PathBuf>,
    /// The home folder and its parents: they may not go themselves, but
    /// their other contents are free.
    never: Vec<PathBuf>,
}

/// An absolute, `..`-free spelling of `path` with the folder holding it
/// resolved through symbolic links (the entry itself is not followed).
fn resolve(path: &Path) -> PathBuf {
    let Ok(abs) = std::path::absolute(path) else {
        return normalize_lexically(path);
    };
    let abs = normalize_lexically(&abs);
    match (
        abs.parent().and_then(|p| p.canonicalize().ok()),
        abs.file_name(),
    ) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => abs,
    }
}

impl Guard {
    /// A guard for the `protect` setting (`~` is `home`) plus the always
    /// protected folders.
    pub fn new(protect: &[String], home: Option<&Path>) -> Guard {
        let tree = protect
            .iter()
            .map(|p| match (p.strip_prefix('~'), home) {
                (Some(rest), Some(home)) => {
                    resolve(&home.join(rest.trim_start_matches(['/', '\\'])))
                }
                _ => resolve(Path::new(p)),
            })
            .collect();
        let mut never = Vec::new();
        if let Some(home) = home {
            let home = resolve(home);
            never.extend(home.ancestors().map(Path::to_path_buf));
        }
        Guard { tree, never }
    }

    /// Why `path` may not be deleted, trashed or moved away, if it may not.
    pub fn refuses(&self, path: &Path) -> Option<String> {
        let path = resolve(path);
        if self.never.contains(&path) {
            return Some(format!(
                "{} is your home folder or one of its parents",
                path.display()
            ));
        }
        self.tree
            .iter()
            .find(|p| path.starts_with(p) || p.starts_with(&path))
            .map(|p| {
                format!(
                    "{} is protected by [safety] protect ({})",
                    path.display(),
                    p.display()
                )
            })
    }

    /// Checks the paths a job would delete, trash or move away.
    pub fn check(&self, spec: &JobSpec) -> Result<(), String> {
        let paths: &[PathBuf] = match spec {
            JobSpec::Delete { paths } | JobSpec::Trash { paths } => paths,
            JobSpec::Move { sources, .. } => sources,
            _ => return Ok(()),
        };
        match paths.iter().find_map(|p| self.refuses(p)) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(protect: &[&str], home: &Path) -> Guard {
        let list: Vec<String> = protect.iter().map(|s| (*s).to_owned()).collect();
        Guard::new(&list, Some(home))
    }

    #[test]
    fn home_and_its_parents_are_never_removable_but_their_contents_are() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("u");
        std::fs::create_dir_all(home.join("docs")).unwrap();
        let g = guard(&[], &home);
        assert!(g.refuses(&home).is_some());
        assert!(g.refuses(tmp.path()).is_some());
        assert!(g.refuses(&home.join("docs")).is_none());
        assert!(
            g.refuses(&home.join("../u")).is_some(),
            "dots do not hide it"
        );
    }

    #[test]
    fn protected_trees_refuse_themselves_their_parents_and_children() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("u");
        let work = home.join("work");
        std::fs::create_dir_all(work.join("a")).unwrap();
        let g = guard(&[work.to_str().unwrap()], &home);
        assert!(g.refuses(&work).is_some());
        assert!(g.refuses(&work.join("a")).is_some());
        assert!(g.refuses(&home.join("other")).is_none());
    }

    #[test]
    fn tilde_means_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("u");
        std::fs::create_dir_all(home.join("keep")).unwrap();
        let g = guard(&["~/keep"], &home);
        assert!(g.refuses(&home.join("keep/file")).is_some());
    }

    #[test]
    fn only_removing_jobs_are_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let g = guard(&[], tmp.path());
        let p = vec![tmp.path().to_path_buf()];
        assert!(g.check(&JobSpec::Trash { paths: p.clone() }).is_err());
        assert!(g.check(&JobSpec::Delete { paths: p.clone() }).is_err());
        assert!(
            g.check(&JobSpec::Move {
                sources: p.clone(),
                dest: tmp.path().join("x")
            })
            .is_err()
        );
        let copy = JobSpec::Copy {
            sources: p,
            dest: tmp.path().join("x"),
        };
        assert!(g.check(&copy).is_ok());
    }
}
