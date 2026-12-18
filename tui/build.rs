//! Records the git commit farm is built from, for `farm --version`.
//!
//! `FARM_BUILD_COMMIT` overrides it (for packagers building from a source
//! archive). Otherwise `git rev-parse` is asked, but only when the
//! workspace itself is the top of a git work tree, so a source archive
//! unpacked inside some other repository does not report that
//! repository's commit. Without git or `.git` the version stands alone.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn commit(root: &Path) -> Option<String> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    if !same_dir(Path::new(&top), root) {
        return None;
    }
    git(root, &["rev-parse", "--short=12", "HEAD"])
}

/// Asks cargo to rerun this script when HEAD or the branch it names moves.
fn watch_git(root: &Path) {
    let git_dir = root.join(".git");
    let head = git_dir.join("HEAD");
    if !head.is_file() {
        return;
    }
    println!("cargo:rerun-if-changed={}", head.display());
    if let Ok(text) = std::fs::read_to_string(&head)
        && let Some(reference) = text.trim().strip_prefix("ref: ")
    {
        let file = git_dir.join(reference);
        if file.is_file() {
            println!("cargo:rerun-if-changed={}", file.display());
        }
    }
    let packed = git_dir.join("packed-refs");
    if packed.is_file() {
        println!("cargo:rerun-if-changed={}", packed.display());
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=FARM_BUILD_COMMIT");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest
        .parent()
        .map_or(manifest.clone(), Path::to_path_buf);
    let commit = match std::env::var("FARM_BUILD_COMMIT") {
        Ok(c) if !c.trim().is_empty() => Some(c.trim().to_owned()),
        _ => {
            watch_git(&root);
            commit(&root)
        }
    };
    if let Some(commit) = commit {
        println!("cargo:rustc-env=FARM_GIT_COMMIT={commit}");
    }
}
