//! The generated files under `doc/` (manual page, shell completions) must
//! match what the code generates. Run with `FARM_UPDATE_DOCS=1` to
//! rewrite them after changing options, keys or the generators.

use farm_tui::cli::Shell;
use farm_tui::completions::script;
use farm_tui::manpage::man_page;
use std::path::PathBuf;

fn check(relative: &str, expected: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative);
    if std::env::var_os("FARM_UPDATE_DOCS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, expected).unwrap();
        return;
    }
    let actual = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "{relative} is out of date; rerun with FARM_UPDATE_DOCS=1"
    );
}

#[test]
fn man_page_is_current() {
    check("doc/farm.1", &man_page());
}

#[test]
fn completion_scripts_are_current() {
    check("doc/completions/farm.bash", &script(Shell::Bash));
    check("doc/completions/_farm", &script(Shell::Zsh));
    check("doc/completions/farm.fish", &script(Shell::Fish));
}
