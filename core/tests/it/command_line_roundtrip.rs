//! Command-line parsing round trips: any directory name, quoted, must come
//! back as exactly that directory, and editing never splits characters.

use farm_core::command_line::{CommandLine, History};
use farm_core::dispatch::{Command, parse_command};
use proptest::prelude::*;
use std::path::{Path, PathBuf};

fn cwd() -> PathBuf {
    PathBuf::from("/work/dir")
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    /// A name without quotes of its own, wrapped in either quote, is
    /// taken literally: spaces kept, and no `~` or `-` interpretation.
    #[test]
    fn quoted_names_round_trip(name in "[^\"'\\x00]{1,20}", double in any::<bool>()) {
        let q = if double { '"' } else { '\'' };
        let line = format!("cd {q}{name}{q}");
        let home = Path::new("/home/u");
        prop_assert_eq!(
            parse_command(&line, &cwd(), Some(home)),
            Command::ChangeDir(cwd().join(&name)),
            "line {:?}", line
        );
    }

    /// Unquoted plain names round-trip too.
    #[test]
    fn plain_names_round_trip(name in "[a-zA-Z0-9_.][a-zA-Z0-9_. -]{0,15}[a-zA-Z0-9_.]") {
        prop_assume!(name != "-" && !name.starts_with('~'));
        let line = format!("  cd \t{name}  ");
        prop_assert_eq!(parse_command(&line, &cwd(), None), Command::ChangeDir(cwd().join(&name)));
    }

    #[test]
    fn anything_else_is_a_trimmed_shell_command(line in "\\PC{0,30}") {
        let cmd = parse_command(&line, &cwd(), Some(Path::new("/h")));
        let t = line.trim();
        let is_cd = t == "cd" || (t.starts_with("cd") && t[2..].starts_with(char::is_whitespace));
        match cmd {
            Command::Shell(s) => {
                prop_assert!(!is_cd);
                prop_assert_eq!(s, t);
            }
            Command::Empty => prop_assert!(t.is_empty()),
            _ => prop_assert!(is_cd),
        }
    }

    /// Random edits keep the cursor on a character boundary and never panic.
    #[test]
    fn editing_never_splits_characters(
        ops in proptest::collection::vec((0..9u8, prop_oneof![Just('a'), Just('é'), Just('日'), Just('😀'), Just(' ')]), 0..60)
    ) {
        let mut line = CommandLine::new();
        let mut hist = History::new(3);
        for (op, c) in ops {
            match op {
                0 => line.insert_char(c),
                1 => line.backspace(),
                2 => line.delete_forward(),
                3 => line.move_left(),
                4 => line.move_right(),
                5 => line.delete_word_back(),
                6 => line.insert_str("x日 "),
                7 => {
                    let text = line.submit();
                    hist.push(&text);
                }
                _ => {
                    if let Some(prev) = hist.older(line.text()) {
                        let prev = prev.to_owned();
                        line.set_text(&prev);
                    }
                }
            }
            prop_assert!(line.text().is_char_boundary(line.cursor()));
            prop_assert!(line.cursor() <= line.text().len());
            prop_assert!(hist.len() <= 3);
        }
    }
}

#[test]
fn quoted_dash_and_tilde_are_directory_names() {
    let home = Path::new("/home/u");
    assert_eq!(
        parse_command("cd -", &cwd(), Some(home)),
        Command::ChangeDirBack
    );
    assert_eq!(
        parse_command("cd ~", &cwd(), Some(home)),
        Command::ChangeDir(home.into())
    );
    assert_eq!(
        parse_command("cd \"-\"", &cwd(), Some(home)),
        Command::ChangeDir(cwd().join("-"))
    );
    assert_eq!(
        parse_command("cd '~'", &cwd(), Some(home)),
        Command::ChangeDir(cwd().join("~"))
    );
    assert_eq!(
        parse_command("cd \"~/x\"", &cwd(), Some(home)),
        Command::ChangeDir(cwd().join("~/x"))
    );
}
