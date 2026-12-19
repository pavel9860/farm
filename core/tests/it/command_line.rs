//! Command line: UTF-8-safe editing, history navigation, and `cd`
//! dispatch.

use farm_core::command_line::{CommandLine, History};
use farm_core::dispatch::{Command, parse_command};
use std::path::{Path, PathBuf};

fn line(text: &str) -> CommandLine {
    let mut cl = CommandLine::new();
    cl.set_text(text);
    cl
}

#[test]
fn editing_never_splits_multibyte_characters() {
    let mut cl = CommandLine::new();
    for c in "aé✓🦀".chars() {
        cl.insert_char(c);
    }
    cl.backspace();
    assert_eq!(cl.text(), "aé✓");
    cl.move_left();
    cl.move_left();
    cl.delete_forward();
    assert_eq!(cl.text(), "a✓");
    assert_eq!(cl.cursor(), 1);
    cl.insert_str("ß€");
    assert_eq!(cl.text(), "aß€✓");
    assert_eq!(cl.cursor(), "aß€".len());
}

#[test]
fn edge_moves_do_nothing_at_the_ends() {
    let mut cl = CommandLine::new();
    cl.backspace();
    cl.delete_forward();
    cl.move_left();
    cl.move_right();
    assert_eq!((cl.text(), cl.cursor()), ("", 0));
}

#[test]
fn home_end_clear_set_text_submit() {
    let mut cl = line("ls -la");
    assert_eq!(cl.cursor(), 6, "set_text puts the cursor at the end");
    cl.home();
    cl.insert_char('#');
    assert_eq!(cl.text(), "#ls -la");
    cl.end();
    cl.insert_char('!');
    assert_eq!(cl.text(), "#ls -la!");
    cl.clear();
    assert!(cl.is_empty());
    assert_eq!(cl.cursor(), 0);
    cl.set_text("echo");
    assert_eq!(cl.submit(), "echo");
    assert_eq!((cl.text(), cl.cursor()), ("", 0));
}

#[test]
fn delete_word_back_removes_trailing_space_then_word() {
    let mut cl = line("git commit  ");
    cl.delete_word_back();
    assert_eq!(cl.text(), "git ");
    cl.delete_word_back();
    assert_eq!(cl.text(), "");
    cl.delete_word_back();
    assert_eq!(cl.text(), "");

    let mut cl = line("cp ünïcödé dest");
    for _ in 0.."dest".len() {
        cl.move_left();
    }
    cl.delete_word_back();
    assert_eq!(cl.text(), "cp dest", "deletes only before the cursor");
    assert_eq!(cl.cursor(), 3);
}

#[test]
fn history_navigates_and_preserves_the_draft() {
    let mut h = History::new(10);
    h.push("one");
    h.push("two");
    assert_eq!(h.older("dra"), Some("two"));
    assert_eq!(h.older("ignored"), Some("one"));
    assert_eq!(h.older("ignored"), Some("one"), "stays at the oldest");
    assert_eq!(h.newer(), Some("two"));
    assert_eq!(
        h.newer(),
        Some("dra"),
        "past the newest returns the in-progress line"
    );
    assert_eq!(h.newer(), None, "navigation has ended");
}

#[test]
fn history_dedupes_consecutive_repeats_and_ignores_blanks() {
    let mut h = History::new(10);
    h.push("make");
    h.push("make");
    h.push("   ");
    h.push("");
    h.push("ls");
    h.push("make");
    assert_eq!(h.iter().collect::<Vec<_>>(), ["make", "ls", "make"]);
}

#[test]
fn history_is_bounded_and_push_resets_navigation() {
    let mut h = History::new(3);
    for cmd in ["a", "b", "c", "d"] {
        h.push(cmd);
    }
    assert_eq!(h.iter().collect::<Vec<_>>(), ["b", "c", "d"]);
    assert_eq!(h.older(""), Some("d"));
    h.push("e");
    assert_eq!(h.older(""), Some("e"), "a push restarts from the newest");
    assert_eq!(h.len(), 3);

    let mut empty = History::new(5);
    assert_eq!(empty.older("x"), None);
    assert_eq!(empty.newer(), None);
    assert!(empty.is_empty());
}

const CWD: &str = "/work/dir";
const HOME: &str = "/home/me";

fn parse(input: &str) -> Command {
    parse_command(input, Path::new(CWD), Some(Path::new(HOME)))
}

fn cd(path: &str) -> Command {
    Command::ChangeDir(PathBuf::from(path))
}

#[test]
fn cd_forms() {
    assert_eq!(parse("cd"), cd(HOME));
    assert_eq!(parse("  cd   "), cd(HOME));
    assert_eq!(parse("cd -"), Command::ChangeDirBack);
    assert_eq!(parse("cd ~"), cd(HOME));
    assert_eq!(parse("cd ~/src"), cd("/home/me/src"));
    assert_eq!(parse("cd /etc"), cd("/etc"));
    assert_eq!(parse("cd sub/x"), cd("/work/dir/sub/x"));
    assert_eq!(parse("cd .."), cd("/work/dir/.."));
}

#[test]
fn cd_strips_one_level_of_matching_quotes() {
    assert_eq!(parse("cd \"my dir\""), cd("/work/dir/my dir"));
    assert_eq!(parse("cd 'my dir'"), cd("/work/dir/my dir"));
    assert_eq!(parse("cd \"'x'\""), cd("/work/dir/'x'"));
    assert_eq!(
        parse("cd \"x'"),
        cd("/work/dir/\"x'"),
        "mismatched quotes are kept"
    );
}

#[test]
fn without_home_tilde_stays_literal_and_bare_cd_is_empty() {
    let cwd = Path::new(CWD);
    assert_eq!(parse_command("cd", cwd, None), Command::Empty);
    assert_eq!(parse_command("cd ~/x", cwd, None), cd("/work/dir/~/x"));
}

#[test]
fn everything_else_goes_to_the_shell() {
    assert_eq!(parse(""), Command::Empty);
    assert_eq!(parse("   "), Command::Empty);
    assert_eq!(parse("  ls -la  "), Command::Shell("ls -la".into()));
    assert_eq!(parse("cdrecord x"), Command::Shell("cdrecord x".into()));
    assert_eq!(parse("echo cd /"), Command::Shell("echo cd /".into()));
}
