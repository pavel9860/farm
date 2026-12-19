//! Key-sequence tests for the panels screen: navigation, selection, the
//! command line, quick search, view and sort keys, histories and mouse.

use crate::common::*;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use farm_core::sort::SortKey;
use farm_core::view::ViewMode;
use farm_tui::app::Screen;
use farm_tui::app::dialog::{Control, Dialog, MenuKind};
use farm_tui::event::{AppEvent, Effect};
use std::fs;
use std::time::{Duration, Instant};

const NONE: KeyModifiers = KeyModifiers::NONE;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;

fn fixture() -> (tempfile::TempDir, farm_tui::app::App) {
    let dir = crate::tmp();
    populate(
        dir.path(),
        &[
            "alpha/",
            "beta/",
            "gamma.txt",
            "delta.rs",
            "a b.bin",
            ".hidden",
        ],
    );
    populate(&dir.path().join("alpha"), &["inner.txt"]);
    let app = app(dir.path(), dir.path());
    (dir, app)
}

#[test]
fn enter_and_leave_a_directory_lands_on_where_we_came_from() {
    let (dir, mut app) = fixture();
    goto(&mut app, "alpha");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir.path().join("alpha"));
    assert_eq!(cursor_name(&app), "..");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir.path());
    assert_eq!(cursor_name(&app), "alpha");

    press(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
    assert_eq!(app.active_panel().cwd(), dir.path().join("alpha"));
    press(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
    assert_eq!(app.active_panel().cwd(), dir.path());
    assert_eq!(cursor_name(&app), "alpha");

    ctrl(&mut app, '\\');
    assert_eq!(
        app.active_panel().cwd(),
        dir.path().ancestors().last().unwrap(),
        "Ctrl+\\ goes to the root of the current drive"
    );
}

#[test]
fn cursor_keys_move_and_tab_switches_panels() {
    let (_dir, mut app) = fixture();
    key(&mut app, KeyCode::End);
    let last = app.active_panel().len() - 1;
    assert_eq!(app.active_panel().cursor(), last);
    key(&mut app, KeyCode::Home);
    assert_eq!(app.active_panel().cursor(), 0);
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.active_panel().cursor(), last);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.active_panel().cursor(), last - 1);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.active(), 1);
    assert_eq!(app.active_panel().cursor(), 0);
}

#[test]
fn insert_and_shift_arrows_toggle_selection() {
    let (_dir, mut app) = fixture();
    goto(&mut app, "alpha");
    key(&mut app, KeyCode::Insert);
    assert_eq!(app.active_panel().selected_count(), 1);
    assert_eq!(cursor_name(&app), "beta");
    press(&mut app, KeyCode::Down, SHIFT);
    assert_eq!(app.active_panel().selected_count(), 2);
    key(&mut app, KeyCode::Up);
    assert_eq!(cursor_name(&app), "beta");
    press(&mut app, KeyCode::Up, SHIFT);
    assert_eq!(
        app.active_panel().selected_count(),
        1,
        "Shift+Up toggles the cursor row off"
    );
    assert_eq!(cursor_name(&app), "alpha");
}

#[test]
fn gray_keys_select_deselect_and_invert_by_mask() {
    let (_dir, mut app) = fixture();
    key(&mut app, KeyCode::Char('+'));
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("select dialog expected");
    };
    assert_eq!(form.text(0), "*");
    key(&mut app, KeyCode::Backspace);
    type_text(&mut app, "*.txt");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_none());
    assert_eq!(app.active_panel().selected_count(), 1);

    key(&mut app, KeyCode::Char('*'));
    assert_eq!(app.active_panel().selected_count(), 5);
    key(&mut app, KeyCode::Char('-'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().selected_count(), 0);
    assert!(app.command_line().is_empty(), "gray keys must not type");

    type_text(&mut app, "x+");
    assert_eq!(app.command_line().text(), "x+");
}

#[test]
fn command_line_handles_cd_and_runs_other_commands_in_the_panel_dir() {
    let (dir, mut app) = fixture();
    type_text(&mut app, "cd alpha");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir.path().join("alpha"));
    type_text(&mut app, "cd -");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir.path());

    type_text(&mut app, "echo hi");
    let fx = key(&mut app, KeyCode::Enter);
    assert_eq!(
        fx,
        vec![Effect::RunShell {
            cmd: "echo hi".into(),
            cwd: dir.path().to_path_buf()
        }]
    );
    assert!(app.command_line().is_empty());

    ctrl(&mut app, 'e');
    assert_eq!(app.command_line().text(), "echo hi");
    ctrl(&mut app, 'e');
    assert_eq!(app.command_line().text(), "cd -");
    ctrl(&mut app, 'x');
    assert_eq!(app.command_line().text(), "echo hi");
    press(&mut app, KeyCode::Up, KeyModifiers::ALT);
    assert_eq!(app.command_line().text(), "cd -");
    key(&mut app, KeyCode::Esc);
    assert!(app.command_line().is_empty());

    type_text(&mut app, "cd /nonexistent-farm-dir");
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.dialog(), Some(Dialog::Message(m)) if m.error));
    assert_eq!(app.active_panel().cwd(), dir.path());
}

#[test]
fn command_line_editing_keys() {
    let (dir, mut app) = fixture();
    type_text(&mut app, "ls ");
    goto(&mut app, "a b.bin");
    press(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    let q = if cfg!(windows) { '"' } else { '\'' };
    assert_eq!(app.command_line().text(), format!("ls {q}a b.bin{q} "));
    ctrl(&mut app, 'w');
    assert_eq!(app.command_line().text(), format!("ls {q}a "));
    ctrl(&mut app, 'w');
    assert_eq!(app.command_line().text(), "ls ");
    ctrl(&mut app, '[');
    let dir_text = format!("{}{}", dir.path().display(), std::path::MAIN_SEPARATOR);
    let expected = format!("ls {}", farm_tui::shell::quote(&dir_text));
    assert_eq!(app.command_line().text(), expected);
    key(&mut app, KeyCode::Esc);
    alt(&mut app, ']');
    assert_eq!(app.command_line().text(), farm_tui::shell::quote(&dir_text));
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Delete);
    assert!(!app.command_line().text().starts_with('/'));
    app.handle_event(AppEvent::Paste("pasted\ntext".into()));
    assert!(app.command_line().text().starts_with("pasted text"));
}

#[test]
fn enter_on_files_follows_associations_and_f4_edits() {
    let (dir, mut app) = fixture();
    goto(&mut app, "gamma.txt");
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.screen(), Screen::Viewer(_)));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));

    goto(&mut app, "a b.bin");
    let fx = key(&mut app, KeyCode::Enter);
    assert_eq!(
        fx,
        vec![Effect::OpenSystem {
            path: dir.path().join("a b.bin")
        }]
    );
    let fx = fkey(&mut app, 4, KeyModifiers::SHIFT);
    assert_eq!(
        fx,
        vec![Effect::Edit {
            path: dir.path().join("a b.bin"),
            cwd: dir.path().to_path_buf()
        }]
    );
    goto(&mut app, "alpha");
    assert!(
        fkey(&mut app, 4, NONE).is_empty(),
        "F4 on a directory does nothing"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "hidden means a dot-name on Unix but a file attribute on Windows"
)]
fn sort_view_hidden_swap_and_hide_keys() {
    let (dir, mut app) = fixture();
    fs::write(dir.path().join("big.dat"), vec![0u8; 5000]).unwrap();
    ctrl(&mut app, 'r');
    fkey(&mut app, 6, KeyModifiers::CONTROL);
    assert_eq!(app.active_panel().sort().key, SortKey::Size);
    assert!(!app.active_panel().sort().reverse);
    fkey(&mut app, 6, KeyModifiers::CONTROL);
    assert!(app.active_panel().sort().reverse);
    fkey(&mut app, 3, KeyModifiers::CONTROL);
    assert_eq!(app.active_panel().sort().key, SortKey::Name);

    ctrl(&mut app, '1');
    assert_eq!(app.active_panel().view_mode, ViewMode::Brief);
    ctrl(&mut app, '4');
    assert_eq!(app.active_panel().view_mode, ViewMode::Detailed);

    let with_hidden = app.active_panel().len();
    ctrl(&mut app, 'h');
    assert_eq!(app.active_panel().len(), with_hidden - 1);

    key(&mut app, KeyCode::Tab);
    type_text(&mut app, "cd alpha");
    key(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    assert_eq!(app.panel(0).cwd(), dir.path().join("alpha"));
    assert_eq!(app.panel(1).cwd(), dir.path());

    ctrl(&mut app, 'p');
    assert!(app.inactive_hidden());
    ctrl(&mut app, 'p');
    assert!(!app.inactive_hidden());
}

#[test]
fn quick_search_narrows_and_cycles() {
    let (dir, mut app) = fixture();
    populate(dir.path(), &["delta2.rs"]);
    ctrl(&mut app, 'r');
    settle(&mut app);
    alt(&mut app, 'd');
    assert_eq!(app.quick_search(), Some("d"));
    assert_eq!(cursor_name(&app), "delta.rs");
    type_text(&mut app, "q");
    assert_eq!(
        app.quick_search(),
        Some("d"),
        "a character with no match is refused"
    );
    key(&mut app, KeyCode::Down);
    assert_eq!(cursor_name(&app), "delta2.rs");
    key(&mut app, KeyCode::Up);
    assert_eq!(cursor_name(&app), "delta.rs");
    type_text(&mut app, "elta2");
    assert_eq!(cursor_name(&app), "delta2.rs");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.quick_search(), None);
    assert!(app.command_line().is_empty());
}

#[test]
fn f7_makes_a_folder_and_puts_the_cursor_on_it() {
    let (dir, mut app) = fixture();
    fkey(&mut app, 7, NONE);
    type_text(&mut app, "new/deeper");
    key(&mut app, KeyCode::Enter);
    assert!(dir.path().join("new/deeper").is_dir());
    assert_eq!(cursor_name(&app), "new");

    fkey(&mut app, 7, NONE);
    type_text(&mut app, "new");
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.dialog(), Some(Dialog::Message(m)) if m.error));
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_none());
}

#[test]
fn shift_f6_renames_in_place() {
    let (dir, mut app) = fixture();
    goto(&mut app, "gamma.txt");
    fkey(&mut app, 6, SHIFT);
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("rename dialog expected");
    };
    assert_eq!(form.text(0), "gamma.txt");
    for _ in 0.."gamma.txt".len() {
        key(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "omega.txt");
    key(&mut app, KeyCode::Enter);
    assert!(app.dialog().is_none());
    assert!(dir.path().join("omega.txt").exists());
    assert!(!dir.path().join("gamma.txt").exists());
    assert_eq!(cursor_name(&app), "omega.txt");
}

#[test]
fn folder_and_command_history_menus() {
    let (dir, mut app) = fixture();
    goto(&mut app, "alpha");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    goto(&mut app, "beta");
    key(&mut app, KeyCode::Enter);
    fkey(&mut app, 12, KeyModifiers::ALT);
    let Some(Dialog::Menu(menu)) = app.dialog() else {
        panic!("folder history expected");
    };
    let MenuKind::FolderHistory(dirs) = &menu.kind else {
        panic!("folder history expected");
    };
    assert_eq!(dirs[0], dir.path().join("beta"));
    assert_eq!(dirs[1], dir.path().to_path_buf());
    assert_eq!(
        dirs.iter().filter(|d| **d == dir.path()).count(),
        1,
        "deduplicated"
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir.path().join("alpha"));

    type_text(&mut app, "true");
    key(&mut app, KeyCode::Enter);
    fkey(&mut app, 8, KeyModifiers::ALT);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.command_line().text(), "true");
}

#[test]
fn watcher_changes_refresh_and_highlight() {
    let (dir, mut app) = fixture();
    fs::write(dir.path().join("fresh.txt"), "new").unwrap();
    app.handle_event(AppEvent::DirsChanged(vec![dir.path().to_path_buf()]));
    assert!(
        pump_until(&mut app, Duration::from_secs(5), |a| a
            .active_panel()
            .entries()
            .any(|e| e.name == "fresh.txt")),
        "listed after the watcher event"
    );
    let fresh = app
        .active_panel()
        .entries()
        .find(|e| e.name == "fresh.txt")
        .expect("listed");
    let now = Instant::now();
    assert!(
        app.active_panel()
            .is_recently_changed(&fresh.file_name, now, Duration::from_secs(5))
    );
    app.handle_event(AppEvent::Tick(now + Duration::from_secs(6)));
    assert!(app.active_panel().recently_changed().is_empty());
}

#[test]
fn mouse_click_focuses_and_double_click_enters() {
    let (dir, mut app) = fixture();
    let rect = app_list_rect(&mut app, 1);
    let at = Instant::now();
    let click = |row: u16| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.0 + 2,
        row: rect.1 + row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_event(AppEvent::Mouse {
        event: click(1),
        at,
    });
    assert_eq!(app.active(), 1);
    assert_eq!(cursor_name(&app), "alpha");
    app.handle_event(AppEvent::Mouse {
        event: click(1),
        at: at + Duration::from_millis(100),
    });
    assert_eq!(app.active_panel().cwd(), dir.path().join("alpha"));

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: rect.0 + 2,
        row: rect.1,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_event(AppEvent::Mouse { event: wheel, at });
    assert_eq!(app.active_panel().cursor(), 1);
}

/// Top-left cell of panel `i`'s file list at the default test size.
fn app_list_rect(app: &mut farm_tui::app::App, i: usize) -> (u16, u16) {
    let layout = farm_tui::layout::main_layout(
        ratatui::layout::Rect::new(0, 0, W, H),
        app.active(),
        false,
        false,
    );
    let list = farm_tui::layout::panel_layout(layout.panels[i].unwrap()).list;
    (list.x, list.y)
}

#[test]
fn f9_options_menu_changes_settings() {
    let (_dir, mut app) = fixture();
    fkey(&mut app, 9, NONE);
    assert!(matches!(app.dialog(), Some(Dialog::Menu(_))));
    for _ in 0..5 {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().view_mode, ViewMode::Brief);
    assert!(app.dialog().is_none());

    let theme = app.styles().theme_name();
    fkey(&mut app, 9, NONE);
    for _ in 0..11 {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    assert_ne!(app.styles().theme_name(), theme);
    assert!(
        matches!(app.dialog(), Some(Dialog::Menu(_))),
        "toggles keep the menu open"
    );
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Enter);
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("filter form expected");
    };
    assert!(matches!(form.controls[0], Control::Text { .. }));
    type_text(&mut app, "*.rs");
    key(&mut app, KeyCode::Enter);
    let names: Vec<_> = app
        .active_panel()
        .entries()
        .map(|e| e.name.clone())
        .collect();
    assert!(names.contains(&"delta.rs".to_owned()));
    assert!(!names.contains(&"gamma.txt".to_owned()));
    assert!(
        names.contains(&"alpha".to_owned()),
        "directories stay visible"
    );
}

#[test]
fn f1_help_and_f2_empty_user_menu() {
    let (_dir, mut app) = fixture();
    fkey(&mut app, 1, NONE);
    assert!(matches!(app.screen(), Screen::Help { .. }));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.screen(), Screen::Panels));
    fkey(&mut app, 2, NONE);
    let Some(Dialog::Message(m)) = app.dialog() else {
        panic!("message expected");
    };
    assert_eq!(m.title, "User menu");
    assert_eq!(m.lines[0], "The user menu is empty.");
}

#[test]
fn quick_view_follows_the_cursor() {
    let (_dir, mut app) = fixture();
    ctrl(&mut app, 'q');
    goto(&mut app, "gamma.txt");
    settle(&mut app);
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Quick view"));
    assert!(contains(&buf, "gamma.txt"), "{}", dump(&buf));
    goto(&mut app, "alpha");
    render(&mut app, W, H);
    settle(&mut app);
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "1 items"), "{}", dump(&buf));
    ctrl(&mut app, 'q');
    assert!(app.quick_view().is_none());
}

#[test]
fn ctrl_o_asks_for_the_user_screen() {
    let (_dir, mut app) = fixture();
    assert_eq!(ctrl(&mut app, 'o'), vec![Effect::ShowUserScreen]);
}

#[test]
fn fullscreen_gives_the_active_panel_every_row() {
    use ratatui::layout::Rect;
    let area = Rect::new(0, 0, W, H);
    let l = farm_tui::layout::main_layout(area, 1, false, true);
    assert_eq!(l.panels, [None, Some(area)]);
    let normal = farm_tui::layout::main_layout(area, 1, false, false);
    assert_eq!(
        normal.panels[0].unwrap().height,
        H - 2,
        "two bars, no key bar"
    );
}
