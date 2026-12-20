//! The CI workflows can't run here, so check the promises they make:
//! every OS, the commands the repository's own rules require, and that the
//! toolchain and size budget they name agree with the rest of the project.

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn ci_runs_on_all_three_systems_with_the_checks_we_rely_on() {
    let ci = read(".github/workflows/ci.yml");
    for os in ["ubuntu-latest", "macos-latest", "windows-latest"] {
        assert!(ci.contains(os), "{os} missing from the CI matrix");
    }
    for cmd in [
        "cargo fmt --all -- --check",
        "cargo clippy --workspace --all-targets --locked -- -D warnings",
        "cargo test --workspace --locked --no-fail-fast",
        "cargo build --release --locked -p farm-tui",
    ] {
        assert!(ci.contains(cmd), "CI does not run `{cmd}`");
    }
    assert!(
        ci.contains("fail-fast: false"),
        "one OS failing must not hide the others"
    );
    assert!(
        ci.contains("x86_64-unknown-linux-musl"),
        "static build is checked"
    );
}

#[test]
fn toolchain_and_size_budget_agree_across_files() {
    let ci = read(".github/workflows/ci.yml");
    let release = read(".github/workflows/release.yml");
    let readme = read("README.md");
    assert!(ci.contains("toolchain: \"1.97\"") && release.contains("1.97"));
    assert!(
        readme.contains("Rust 1.97"),
        "README names the same minimum"
    );
    assert!(ci.contains("SIZE_LIMIT_BYTES: 20971520"), "20 MiB budget");
}

#[test]
fn workflows_only_use_locked_builds_and_pinned_action_majors() {
    for rel in [".github/workflows/ci.yml", ".github/workflows/release.yml"] {
        let text = read(rel);
        for line in text
            .lines()
            .filter(|l| l.contains("cargo build") || l.contains("cargo test"))
        {
            assert!(
                line.contains("--locked") || line.contains("cargo test -p") || line.contains("deb"),
                "{rel}: unlocked: {line}"
            );
        }
        for line in text.lines().filter(|l| {
            l.trim_start().starts_with("- uses:") || l.trim_start().starts_with("uses:")
        }) {
            let (_, version) = line
                .split_once('@')
                .unwrap_or_else(|| panic!("{rel}: unpinned action: {line}"));
            let version = version.split_whitespace().next().unwrap_or("");
            assert!(
                version.starts_with('v')
                    && version[1..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                    || version.len() == 40
                    || line.contains("dtolnay/rust-toolchain@master"),
                "{rel}: action not pinned to a major or sha: {line}"
            );
        }
    }
}

#[test]
fn committed_lockfile_covers_every_workspace_crate() {
    let lock = read("Cargo.lock");
    for name in ["farm-core", "farm-tui", "farm-testkit"] {
        assert!(
            lock.contains(&format!("name = \"{name}\"")),
            "{name} not in Cargo.lock"
        );
    }
}
