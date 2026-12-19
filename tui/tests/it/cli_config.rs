//! CFG-003: `farm --print-default-config` and `farm --check-config`.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn farm(config: &Path, arg: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_farm"))
        .arg(arg)
        .env("FARM_CONFIG", config)
        .output()
        .expect("run farm")
}

#[test]
fn printed_default_config_checks_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let printed = farm(&path, "--print-default-config");
    assert!(printed.status.success());
    assert_eq!(
        String::from_utf8(printed.stdout.clone()).unwrap(),
        farm_tui::settings::default_config_text()
    );
    fs::write(&path, &printed.stdout).unwrap();
    let checked = farm(&path, "--check-config");
    assert!(checked.status.success());
    assert!(String::from_utf8_lossy(&checked.stdout).ends_with("OK\n"));
    assert!(checked.stderr.is_empty());
}

#[test]
fn check_config_reports_positions_and_fails_on_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "[ui]\nshow_hidden = 1\nwat = true\n").unwrap();
    let out = farm(&path, "--check-config");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("line 2, column 15: error:"), "{err}");
    assert!(
        err.contains("line 3, column 1: warning: unknown key `wat`"),
        "{err}"
    );

    fs::write(&path, "[ui]\nwat = true\n").unwrap();
    let out = farm(&path, "--check-config");
    assert_eq!(out.status.code(), Some(0), "warnings alone pass");

    let out = farm(&dir.path().join("missing.toml"), "--check-config");
    assert_eq!(
        out.status.code(),
        Some(1),
        "FARM_CONFIG naming no file fails"
    );
}

#[test]
fn readme_shows_the_current_default_config() {
    let readme = include_str!("../../../README.md").replace("\r\n", "\n");
    assert!(
        readme.contains(&farm_tui::settings::default_config_text()),
        "README.md's Configuration section must match `farm --print-default-config`"
    );
}
