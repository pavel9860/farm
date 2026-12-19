//! The built-in editor (F4) through the app: open, type, save, quit,
//! fall back to $EDITOR for binary files.

use crate::common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{Screen, visible_text};
use farm_tui::event::Effect;
use std::fs;

const NONE: KeyModifiers = KeyModifiers::NONE;

fn open_in_editor(
    name: &str,
    content: &[u8],
) -> (tempfile::TempDir, farm_tui::app::App, Vec<Effect>) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(name), content).unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, name);
    let fx = fkey(&mut app, 4, NONE);
    (dir, app, fx)
}

#[test]
fn f4_edits_and_f2_saves() {
    let (dir, mut app, fx) = open_in_editor("a.txt", b"hello\n");
    assert!(fx.is_empty(), "no external editor");
    assert!(matches!(app.screen(), Screen::Editor(_)));
    key(&mut app, KeyCode::End);
    type_text(&mut app, " world");
    key(&mut app, KeyCode::Enter);
    type_text(&mut app, "ж日");
    let text = lines(&render(&mut app, W, H)).join("\n");
    assert!(text.contains("a.txt [+]"), "{text}");
    assert!(
        text.contains("hello world") && text.contains("ж日"),
        "{text}"
    );
    fkey(&mut app, 2, NONE);
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hello world\nж日\n"
    );
    let text = lines(&render(&mut app, W, H)).join("\n");
    assert!(!text.contains("[+]") && text.contains("Saved"), "{text}");
}

#[test]
fn escape_asks_only_when_modified_and_discard_leaves_the_file() {
    let (dir, mut app, _) = open_in_editor("a.txt", b"x");
    key(&mut app, KeyCode::Esc);
    assert!(
        matches!(app.screen(), Screen::Panels),
        "clean: closes at once"
    );

    goto(&mut app, "a.txt");
    fkey(&mut app, 4, NONE);
    type_text(&mut app, "y");
    key(&mut app, KeyCode::Esc);
    assert!(app.dialog().is_some() && matches!(app.screen(), Screen::Editor(_)));
    key(&mut app, KeyCode::Esc);
    assert!(
        matches!(app.screen(), Screen::Editor(_)),
        "cancel keeps editing"
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.screen(), Screen::Panels), "discard closes");
    assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "x");
}

#[test]
fn undo_redo_and_delete_line_keys() {
    let (_dir, mut app, _) = open_in_editor("a.txt", b"one\ntwo\n");
    ctrl(&mut app, 'y');
    let t = lines(&render(&mut app, W, H)).join("\n");
    assert!(!t.contains("one") && t.contains("two"), "{t}");
    ctrl(&mut app, 'z');
    assert!(lines(&render(&mut app, W, H)).join("\n").contains("one"));
    ctrl(&mut app, 'r');
    assert!(!lines(&render(&mut app, W, H)).join("\n").contains("one"));
}

fn cursor_of(app: &mut farm_tui::app::App) -> (u16, u16) {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(W, H)).unwrap();
    term.draw(|f| farm_tui::ui::render(f, app)).unwrap();
    let c = term.get_cursor_position().unwrap();
    (c.x, c.y)
}

fn shown(app: &mut farm_tui::app::App) -> String {
    lines(&render(app, W, H)).join("\n")
}

#[test]
fn f7_finds_and_selects_text() {
    let (_dir, mut app, _) = open_in_editor("a.txt", b"aaa\nbbb needle\n");
    fkey(&mut app, 7, NONE);
    type_text(&mut app, "needle");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        cursor_of(&mut app),
        (10, 2),
        "cursor after the match, line 2"
    );
    type_text(&mut app, "!");
    assert!(
        shown(&mut app).contains("bbb !"),
        "typing replaces the selected match"
    );
}

#[test]
fn replace_all_and_step_by_step() {
    let (dir, mut app, _) = open_in_editor("a.txt", b"x1 x2 x3\n");
    fkey(&mut app, 7, NONE);
    type_text(&mut app, "x");
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "yy");
    key(&mut app, KeyCode::Enter);
    assert!(
        shown(&mut app).contains("x1 x2 x3"),
        "first Enter only finds"
    );
    for want in ["yy1 x2 x3", "yy1 yy2 x3"] {
        fkey(&mut app, 7, NONE);
        key(&mut app, KeyCode::Enter);
        assert!(shown(&mut app).contains(want), "{want}");
    }

    fkey(&mut app, 7, NONE);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Enter);
    let t = shown(&mut app);
    assert!(t.contains("yy1 yy2 yy3") && t.contains("Replaced 1"), "{t}");
    ctrl(&mut app, 'z');
    assert!(
        shown(&mut app).contains("yy1 yy2 x3"),
        "replace all undone in one step"
    );
    fkey(&mut app, 2, NONE);
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "yy1 yy2 x3\n"
    );
}

#[test]
fn shift_arrows_select_and_clipboard_keys_work() {
    let (_dir, mut app, _) = open_in_editor("a.txt", b"hello world\n");
    for _ in 0..5 {
        press(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    }
    ctrl(&mut app, 'c');
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Char(' '));
    ctrl(&mut app, 'v');
    assert!(shown(&mut app).contains("hello world hello"));
    key(&mut app, KeyCode::Home);
    for _ in 0..6 {
        press(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
    }
    ctrl(&mut app, 'x');
    assert!(shown(&mut app).contains("world hello"));
    assert!(!shown(&mut app).contains("hello world"));
    ctrl(&mut app, 'a');
    key(&mut app, KeyCode::Delete);
    assert!(shown(&mut app).contains("Ln 1/1"), "everything deleted");
}

#[test]
fn paste_events_insert_text() {
    let (_dir, mut app, _) = open_in_editor("a.txt", b"");
    app.handle_event(farm_tui::event::AppEvent::Paste("one\r\ntwo".into()));
    assert!(shown(&mut app).contains("Ln 2/2"));
}

#[test]
fn binary_and_latin1_files_open_in_the_editor_and_save_unchanged() {
    let (dir, mut app, fx) = open_in_editor("b.bin", b"a\0b\xff");
    assert!(fx.is_empty() && matches!(app.screen(), Screen::Editor(_)));
    let t = shown(&mut app);
    assert!(t.contains("Latin-1") && t.contains("a·b"), "{t}");
    fkey(&mut app, 2, NONE);
    assert_eq!(fs::read(dir.path().join("b.bin")).unwrap(), b"a\0b\xff");
}

#[test]
fn oversize_files_show_an_error_not_the_external_editor() {
    let dir = tempfile::tempdir().unwrap();
    let f = fs::File::create(dir.path().join("big.dat")).unwrap();
    f.set_len(farm_core::textedit::MAX_BYTES + 1).unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "big.dat");
    let fx = fkey(&mut app, 4, NONE);
    assert!(
        fx.is_empty() && app.dialog().is_some(),
        "message box, no external effect"
    );
    assert!(matches!(app.screen(), Screen::Panels));
}

#[test]
fn shift_f4_uses_the_external_editor() {
    let (_d, mut app, _) = open_in_editor("t.txt", b"text");
    key(&mut app, KeyCode::Esc);
    goto(&mut app, "t.txt");
    let fx = fkey(&mut app, 4, KeyModifiers::SHIFT);
    assert!(matches!(fx.as_slice(), [Effect::Edit { .. }]), "{fx:?}");
}

#[test]
fn syntax_highlighting_colours_keywords_and_f5_toggles_it() {
    let (_d, mut app, _) = open_in_editor("m.rs", b"fn main() {}\n");
    let fg = |app: &mut farm_tui::app::App| {
        let buf = render(app, W, H);
        (buf[(0, 1)].fg, buf[(3, 1)].fg)
    };
    let (kw, name) = fg(&mut app);
    assert_ne!(kw, name, "`fn` is coloured differently from `main`");
    assert!(
        shown(&mut app).contains("Rust"),
        "{}",
        dump(&render(&mut app, W, H))
    );
    fkey(&mut app, 5, NONE);
    let (kw, name) = fg(&mut app);
    assert_eq!(kw, name, "plain after F5");
    assert!(!shown(&mut app).contains("Rust"));
}

#[test]
fn tabs_wide_characters_and_scrolling_render_within_the_window() {
    assert_eq!(visible_text("a\tb", 0, 10), "a   b");
    assert_eq!(
        visible_text("日本語", 1, 4),
        " 本 ",
        "cut wide chars become blanks"
    );
    assert_eq!(visible_text("abcdef", 2, 3), "cde");
    let long = "x".repeat(300) + "END";
    let (_d, mut app, _) = open_in_editor("long.txt", long.as_bytes());
    key(&mut app, KeyCode::End);
    let t = lines(&render(&mut app, 40, 10)).join("\n");
    assert!(t.contains("END"), "scrolled right to the cursor:\n{t}");
}

#[test]
fn f8_reinterprets_the_encoding_and_refuses_while_modified() {
    let bytes =
        farm_core::textenc::encode("Привет", farm_core::textedit::Encoding::Windows1251, false)
            .unwrap();
    let (dir, mut app, _) = open_in_editor("r.txt", &bytes);
    assert!(shown(&mut app).contains("Latin-1"));
    for _ in 0..10 {
        fkey(&mut app, 8, NONE);
        if shown(&mut app).contains("Windows-1251") {
            break;
        }
    }
    let t = shown(&mut app);
    assert!(t.contains("Windows-1251") && t.contains("Привет"), "{t}");
    type_text(&mut app, "!");
    fkey(&mut app, 8, NONE);
    assert!(
        shown(&mut app).contains("Save or undo"),
        "reload would lose edits"
    );
    fkey(&mut app, 2, NONE);
    assert_eq!(
        fs::read(dir.path().join("r.txt")).unwrap(),
        farm_core::textenc::encode("!Привет", farm_core::textedit::Encoding::Windows1251, false)
            .unwrap()
    );
}

#[test]
fn utf16_files_open_as_text() {
    let bytes =
        farm_core::textenc::encode("hi\nthere", farm_core::textedit::Encoding::Utf16Le, true)
            .unwrap();
    let (dir, mut app, _) = open_in_editor("u.txt", &bytes);
    let t = shown(&mut app);
    assert!(
        t.contains("UTF-16 LE") && t.contains("there") && t.contains("Ln 1/2"),
        "{t}"
    );
    fkey(&mut app, 2, NONE);
    assert_eq!(
        fs::read(dir.path().join("u.txt")).unwrap(),
        bytes,
        "BOM and encoding kept"
    );
}

#[test]
fn tab_follows_the_file_style_and_ctrl_t_trims() {
    let (_d, mut app, _) = open_in_editor("Makefile", b"all:\n\tcc x.c   \n\tcc y.c\n");
    key(&mut app, KeyCode::Tab);
    assert!(
        shown(&mut app).contains("Col 2"),
        "one tab character, not four spaces"
    );
    ctrl(&mut app, 't');
    assert!(shown(&mut app).contains("Trimmed 1 line"));

    let (_d, mut app, _) = open_in_editor("a.py", b"if x:\n    y\n");
    key(&mut app, KeyCode::Tab);
    assert!(shown(&mut app).contains("Col 5"), "four spaces");
}

#[test]
fn editor_keys_from_the_config_rebind_editor_commands() {
    use farm_tui::settings::LoadedConfig;
    let dir = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), b"hi").unwrap();
    let path = cfg.path().join("config.toml");
    fs::write(
        &path,
        "[editor_keys]\n\"ctrl+q\" = \"save\"\n\"F2\" = \"none\"\n\"ctrl+d\" = \"delete_line\"\n",
    )
    .unwrap();
    let loaded = LoadedConfig::from_file(path);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let mut app = app(dir.path(), dir.path());
    app.apply_config(loaded);
    goto(&mut app, "a.txt");
    fkey(&mut app, 4, NONE);
    type_text(&mut app, "!");
    fkey(&mut app, 2, NONE);
    assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "hi");
    ctrl(&mut app, 'q');
    assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "!hi");
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'q');
    assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "");
}
