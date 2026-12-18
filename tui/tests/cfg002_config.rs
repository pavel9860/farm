//! CFG-002: the config file in the app — startup application, the F2 user
//! menu, highlight groups, the date column, error reporting and the F9 >
//! Edit config round trip.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::sort::SortKey;
use farm_core::view::ViewMode;
use farm_tui::app::App;
use farm_tui::app::dialog::{ConfirmKind, Dialog, MenuKind};
use farm_tui::event::{AppEvent, Effect};
use farm_tui::settings::LoadedConfig;
use farm_tui::shell::quote;
use ratatui::style::{Color, Modifier};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

fn configured(left: &Path, right: &Path, toml: &str) -> App {
    let mut app = app(left, right);
    app.apply_config(LoadedConfig::from_text(toml, None));
    app
}

fn message_lines(app: &App) -> Vec<String> {
    match app.dialog() {
        Some(Dialog::Message(m)) => m.lines.clone(),
        _ => panic!("expected a message box"),
    }
}

/// Opens F9 and picks its last item, "Edit config".
fn edit_config(app: &mut App) -> Vec<Effect> {
    fkey(app, 9, KeyModifiers::NONE);
    key(app, KeyCode::End);
    key(app, KeyCode::Enter)
}

fn cwd(app: &App) -> PathBuf {
    app.active_panel().cwd().to_path_buf()
}

const MENU: &str = r#"
[[menu]]
key = "1"
label = "Disk usage"
command = "du -sh {files}"

[[menu]]
key = "e"
label = "Echo stem"
command = "echo {stem}.{ext} in {dir}"

[[menu]]
key = "x"
label = "Remove"
command = "rm {file}"
confirm = true
"#;

#[test]
fn user_menu_hotkey_runs_the_expanded_command() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["my notes.txt", "b.txt"]);
    let mut app = configured(l.path(), r.path(), MENU);
    goto(&mut app, "my notes.txt");
    fkey(&mut app, 2, KeyModifiers::NONE);
    let Some(Dialog::Menu(menu)) = app.dialog() else {
        panic!("F2 opens the user menu");
    };
    assert!(matches!(menu.kind, MenuKind::User(_)));
    assert_eq!(menu.items[0], ("Disk usage".into(), "1".into()));
    let fx = key(&mut app, KeyCode::Char('E'));
    assert_eq!(
        fx,
        vec![Effect::RunShell {
            cmd: format!(
                "echo {}.txt in {}",
                quote("my notes"),
                quote(l.path().to_str().unwrap())
            ),
            cwd: cwd(&app),
        }]
    );
    assert!(app.dialog().is_none());
}

#[test]
fn user_menu_enter_uses_the_selection_for_files() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["a.txt", "b.txt", "c.txt"]);
    let mut app = configured(l.path(), r.path(), MENU);
    goto(&mut app, "a.txt");
    key(&mut app, KeyCode::Insert);
    key(&mut app, KeyCode::Insert);
    fkey(&mut app, 2, KeyModifiers::NONE);
    let fx = key(&mut app, KeyCode::Enter);
    let q = |n: &str| quote(l.path().join(n).to_str().unwrap());
    assert_eq!(
        fx,
        vec![Effect::RunShell {
            cmd: format!("du -sh {} {}", q("a.txt"), q("b.txt")),
            cwd: cwd(&app),
        }]
    );
}

#[test]
fn confirmed_user_menu_entries_ask_first() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["a.txt"]);
    let mut app = configured(l.path(), r.path(), MENU);
    goto(&mut app, "a.txt");
    fkey(&mut app, 2, KeyModifiers::NONE);
    assert!(key(&mut app, KeyCode::Char('x')).is_empty());
    let Some(Dialog::Confirm(c)) = app.dialog() else {
        panic!("confirm = true asks first");
    };
    let expected = format!("rm {}", quote(l.path().join("a.txt").to_str().unwrap()));
    assert!(matches!(&c.kind, ConfirmKind::RunCommand { cmd, .. } if *cmd == expected));
    let fx = key(&mut app, KeyCode::Enter);
    assert_eq!(
        fx,
        vec![Effect::RunShell {
            cmd: expected,
            cwd: cwd(&app)
        }]
    );
}

#[test]
fn user_menu_needs_a_file_for_file_placeholders() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let mut app = configured(l.path(), r.path(), MENU);
    fkey(&mut app, 2, KeyModifiers::NONE);
    assert!(key(&mut app, KeyCode::Char('1')).is_empty());
    assert!(message_lines(&app)[0].contains("needs a file"));
}

#[test]
fn empty_user_menu_explains_itself() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let mut app = app(l.path(), r.path());
    fkey(&mut app, 2, KeyModifiers::NONE);
    assert!(message_lines(&app).join(" ").contains("[[menu]]"));
}

#[test]
fn highlight_colour_appears_in_rendered_cells() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["aaa.txt", "main.rs", "zzz.txt"]);
    let toml = "[[highlight]]\nmask = \"*.rs\"\nfg = \"#ff8000\"\nbold = true\n";
    let mut app = configured(l.path(), r.path(), toml);
    goto(&mut app, "aaa.txt");
    let buf = render(&mut app, W, H);
    let row = lines(&buf)
        .iter()
        .position(|l| l.contains("main.rs"))
        .expect("main.rs is drawn") as u16;
    let col = lines(&buf)[usize::from(row)].find("main.rs").unwrap() as u16;
    let cell = &buf[(col, row)];
    assert_eq!(cell.fg, Color::Rgb(255, 128, 0));
    assert!(cell.modifier.contains(Modifier::BOLD));
    let other_row = lines(&buf)
        .iter()
        .position(|l| l.contains("zzz.txt"))
        .unwrap() as u16;
    let other_col = lines(&buf)[usize::from(other_row)].find("zzz.txt").unwrap() as u16;
    assert_ne!(buf[(other_col, other_row)].fg, Color::Rgb(255, 128, 0));

    goto(&mut app, "main.rs");
    let buf = render(&mut app, W, H);
    assert_ne!(
        buf[(col, row)].fg,
        Color::Rgb(255, 128, 0),
        "the cursor style wins over the highlight"
    );
}

#[test]
fn date_format_drives_the_column_and_info_line() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["dated.txt"]);
    let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::options()
        .write(true)
        .open(l.path().join("dated.txt"))
        .unwrap()
        .set_modified(when)
        .unwrap();
    let local = chrono::DateTime::<chrono::Local>::from(when);

    let mut app = app(l.path(), r.path());
    goto(&mut app, "dated.txt");
    let iso = local.format("%Y-%m-%d %H:%M").to_string();
    let buf = render(&mut app, W, H);
    let shown = lines(&buf).iter().filter(|l| l.contains(&iso)).count();
    assert_eq!(
        shown,
        2,
        "ISO date in the column and the info line\n{}",
        dump(&buf)
    );

    let mut app = configured(l.path(), r.path(), "[ui]\ndate_format = \"%d %B %Y\"\n");
    goto(&mut app, "dated.txt");
    let long = local.format("%d %B %Y").to_string();
    let buf = render(&mut app, W, H);
    let shown = lines(&buf).iter().filter(|l| l.contains(&long)).count();
    assert_eq!(shown, 2, "{}", dump(&buf));
    assert!(!contains(&buf, &iso));
    assert_eq!(app.date_format().width(), "22 September 2026".len() as u16);
}

#[test]
fn malformed_config_shows_errors_and_uses_defaults() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &[".hidden", "shown"]);
    let mut app = configured(
        l.path(),
        r.path(),
        "[ui]\nshow_hidden = true\ndefault_view = \"brief\n",
    );
    let lines = message_lines(&app);
    assert!(
        lines.iter().any(|l| l.starts_with("line 3, column ")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("use their defaults")));
    assert!(
        !app.active_panel().show_hidden(),
        "syntax errors mean defaults"
    );
    assert_eq!(app.active_panel().view_mode, ViewMode::Full);
    key(&mut app, KeyCode::Esc);
    assert!(app.dialog().is_none(), "the message box is dismissable");
}

#[test]
fn invalid_values_keep_their_default_but_the_rest_applies() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let app = configured(
        l.path(),
        r.path(),
        "[ui]\ndate_format = \"%Q\"\ndefault_view = \"detailed\"\ndefault_sort = \"size\"\nsort_reverse = true\n",
    );
    assert!(
        message_lines(&app)
            .iter()
            .any(|l| l.contains("line 2, column 15"))
    );
    assert_eq!(app.date_format().as_str(), "%Y-%m-%d %H:%M");
    for i in 0..2 {
        assert_eq!(app.panel(i).view_mode, ViewMode::Detailed);
        assert_eq!(app.panel(i).sort().key, SortKey::Size);
        assert!(app.panel(i).sort().reverse);
    }
}

#[test]
fn startup_settings_apply_to_both_panels() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &[".hidden"]);
    let app = configured(
        l.path(),
        r.path(),
        "[ui]\nshow_hidden = true\nquick_view_on_start = true\n[jobs]\nserial = false\n",
    );
    assert!(app.dialog().is_none());
    assert!(app.panel(0).show_hidden() && app.panel(1).show_hidden());
    assert!(app.quick_view().is_some());
    let mut app = app;
    fkey(&mut app, 9, KeyModifiers::NONE);
    let Some(Dialog::Menu(options)) = app.dialog() else {
        panic!("F9 opens the options menu");
    };
    assert!(options.items.iter().any(|(l, _)| l.contains("in parallel")));
}

#[test]
fn disabled_confirmation_deletes_without_asking() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["doomed.txt"]);
    let mut app = configured(l.path(), r.path(), "[ui]\nconfirm_delete = false\n");
    goto(&mut app, "doomed.txt");
    fkey(&mut app, 8, KeyModifiers::SHIFT);
    assert!(app.dialog().is_none(), "no confirmation");
    assert!(pump_until(&mut app, Duration::from_secs(10), |_| {
        !l.path().join("doomed.txt").exists()
    }));
}

#[test]
fn trash_still_asks_by_default() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["kept.txt"]);
    let mut app = configured(l.path(), r.path(), "[ui]\nconfirm_delete = false\n");
    goto(&mut app, "kept.txt");
    fkey(&mut app, 8, KeyModifiers::NONE);
    assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
}

#[test]
fn config_associations_win_over_the_defaults() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    populate(l.path(), &["read me.md"]);
    let mut app = configured(
        l.path(),
        r.path(),
        "[[associations]]\nmask = \"*.md\"\naction = { command = \"glow -p {name}\" }\n",
    );
    goto(&mut app, "read me.md");
    let fx = key(&mut app, KeyCode::Enter);
    assert_eq!(
        fx,
        vec![Effect::RunShell {
            cmd: format!("glow -p {}", quote("read me.md")),
            cwd: cwd(&app)
        }]
    );
}

#[test]
fn edit_config_creates_the_file_then_reloads_it() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let home = TempDir::new().unwrap();
    let path = home.path().join("farm").join("config.toml");
    let mut app = app(l.path(), r.path());
    app.apply_config(LoadedConfig {
        path: Some(path.clone()),
        ..LoadedConfig::default()
    });

    let fx = edit_config(&mut app);
    assert_eq!(
        fx,
        vec![Effect::Edit {
            path: path.clone(),
            cwd: cwd(&app)
        }]
    );
    let created = fs::read_to_string(&path).unwrap();
    assert_eq!(created, farm_tui::settings::default_config_text());

    fs::write(
        &path,
        "[ui]\ntheme = \"dos\"\ndate_format = \"%d.%m.%Y\"\ndefault_view = \"brief\"\n",
    )
    .unwrap();
    app.handle_event(AppEvent::Resumed);
    assert_eq!(app.styles().theme_name(), "dos");
    assert_eq!(app.date_format().as_str(), "%d.%m.%Y");
    assert_eq!(app.active_panel().view_mode, ViewMode::Brief);
    assert_eq!(
        app.message().map(|m| m.text.as_str()),
        Some("Configuration reloaded")
    );

    fs::write(&path, "[ui]\ntheme = \"nope\"\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    assert_eq!(
        app.styles().theme_name(),
        "dos",
        "only the editor triggers a reload"
    );
}

#[test]
fn reload_with_errors_keeps_the_previous_config() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "[ui]\ndate_format = \"%d.%m.%Y\"\n").unwrap();
    let mut app = app(l.path(), r.path());
    app.apply_config(LoadedConfig::from_file(path.clone()));
    assert_eq!(app.date_format().as_str(), "%d.%m.%Y");

    edit_config(&mut app);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "[ui]\ndate_format = \"%d.%m.%Y\"\n"
    );
    fs::write(&path, "[ui]\ndate_format = \"%H\"\ntheme = 7\n").unwrap();
    app.handle_event(AppEvent::Resumed);
    let lines = message_lines(&app);
    assert!(
        lines.iter().any(|l| l.contains("line 3, column 9")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("previous configuration")));
    assert_eq!(app.date_format().as_str(), "%d.%m.%Y");
}

#[test]
fn reload_keeps_runtime_toggles_the_file_does_not_change() {
    let (l, r) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "[ui]\ndefault_view = \"wide\"\n").unwrap();
    let mut app = app(l.path(), r.path());
    app.apply_config(LoadedConfig::from_file(path.clone()));
    ctrl(&mut app, '1');
    ctrl(&mut app, 'h');
    assert_eq!(app.active_panel().view_mode, ViewMode::Brief);

    edit_config(&mut app);
    fs::write(
        &path,
        "[ui]\ndefault_view = \"wide\"\nconfirm_trash = false\n",
    )
    .unwrap();
    app.handle_event(AppEvent::Resumed);
    assert_eq!(app.active_panel().view_mode, ViewMode::Brief);
    assert!(app.active_panel().show_hidden());
}
