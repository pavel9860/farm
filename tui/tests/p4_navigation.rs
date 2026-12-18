//! Bookmarks (Ctrl+B, Ctrl+Shift+digit), the jump box (Ctrl+G), `z` on
//! the command line, folder history persistence and the tree panel
//! (Alt+F10), driven through App events.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Overlay};
use std::fs;
use std::path::Path;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

fn cd(app: &mut App, dir: &Path) {
    type_text(app, &format!("cd \"{}\"", dir.display()));
    key(app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), dir);
}

fn bookmarks_open(app: &App) -> bool {
    matches!(app.overlay(), Some(Overlay::Bookmarks(_)))
}

fn jump_results(app: &App) -> Vec<String> {
    match app.overlay() {
        Some(Overlay::Jump(j)) => j
            .results()
            .iter()
            .map(|m| m.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect(),
        _ => panic!("jump box not open"),
    }
}

#[test]
fn bookmarks_menu_adds_goes_labels_and_removes() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["alpha/", "beta/"]);
    let data = tempfile::tempdir().unwrap();
    let alpha = root.path().join("alpha");
    let mut app = app(&alpha, root.path()).with_data_dir(data.path().to_path_buf());

    ctrl(&mut app, 'b');
    assert!(bookmarks_open(&app));
    key(&mut app, KeyCode::Insert);
    assert_eq!(app.bookmarks().items().len(), 1);
    assert_eq!(app.bookmarks().by_key(0).unwrap().path, alpha);
    key(&mut app, KeyCode::F(4));
    type_text(&mut app, "first");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.bookmarks().items()[0].label, "first");
    assert!(bookmarks_open(&app), "label editing keeps the menu open");
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Bookmarks"), "{}", dump(&buf));
    assert!(contains(&buf, "0 first"), "{}", dump(&buf));
    key(&mut app, KeyCode::Esc);
    assert!(app.overlay().is_none());

    cd(&mut app, &root.path().join("beta"));
    press(
        &mut app,
        KeyCode::Char('3'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(
        app.bookmarks().by_key(3).unwrap().path,
        root.path().join("beta")
    );
    assert_eq!(
        app.active_panel().view_mode,
        farm_core::view::ViewMode::default(),
        "Ctrl+Shift+3 is not Ctrl+3"
    );

    ctrl(&mut app, 'b');
    key(&mut app, KeyCode::Char('0'));
    assert!(app.overlay().is_none());
    assert_eq!(app.active_panel().cwd(), alpha);

    ctrl(&mut app, 'b');
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), root.path().join("beta"));

    ctrl(&mut app, 'b');
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Delete);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.bookmarks().items().len(), 1);
    assert!(app.bookmarks().by_key(0).is_none());

    drop(app);
    let saved = fs::read_to_string(data.path().join("bookmarks.toml")).unwrap();
    assert!(
        saved.contains("beta") && !saved.contains("alpha"),
        "{saved}"
    );
    let app = common::app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    assert_eq!(
        app.bookmarks().by_key(3).unwrap().path,
        root.path().join("beta")
    );
}

#[test]
fn missing_bookmarks_are_marked_and_going_there_explains() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["gone/"]);
    let gone = root.path().join("gone");
    let mut app = app(root.path(), root.path());
    cd(&mut app, &gone);
    press(
        &mut app,
        KeyCode::Char('1'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    cd(&mut app, root.path());
    fs::remove_dir(&gone).unwrap();
    ctrl(&mut app, 'b');
    let marked = pump_until(&mut app, WAIT, |a| match a.overlay() {
        Some(Overlay::Bookmarks(m)) => m.is_missing(&gone),
        _ => false,
    });
    assert!(marked, "the missing folder is detected");
    render(&mut app, 30, 8);
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.active_panel().cwd(), root.path());
    let msg = app.message().expect("message").text.clone();
    assert!(msg.contains("no longer exists"), "{msg}");
    assert!(app.dialog().is_none(), "a status message, not an error box");
}

#[test]
fn corrupt_state_files_are_set_aside_with_a_warning() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    fs::write(data.path().join("bookmarks.toml"), "[[[ nope").unwrap();
    fs::write(data.path().join("frecency.txt"), [0xff, 0xfe, 0x00]).unwrap();
    let app = app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    assert!(app.bookmarks().items().is_empty());
    let msg = app.message().expect("warning").text.clone();
    assert!(msg.contains("bookmarks.toml"), "{msg}");
    assert!(data.path().join("bookmarks.toml.corrupt").exists());
    assert!(data.path().join("frecency.txt.corrupt").exists());
    drop(app);
    let names: Vec<String> = fs::read_dir(data.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(!names.iter().any(|n| n.contains(".tmp-")), "{names:?}");
    assert!(names.contains(&"frecency.txt".to_owned()));
}

#[test]
fn jump_box_ranks_by_words_and_frecency_and_enter_jumps() {
    let root = tempfile::tempdir().unwrap();
    populate(
        root.path(),
        &[
            "work/",
            "work/farm/",
            "play/",
            "play/farmhouse/",
            "farm-notes/",
            "docs/",
        ],
    );
    let mut app = app(root.path(), root.path());
    let farm = root.path().join("work/farm");
    let house = root.path().join("play/farmhouse");
    for _ in 0..3 {
        cd(&mut app, &house);
    }
    cd(&mut app, &farm);
    cd(&mut app, &root.path().join("docs"));

    ctrl(&mut app, 'g');
    type_text(&mut app, "farm");
    assert_eq!(jump_results(&app), ["farmhouse", "farm"]);
    key(&mut app, KeyCode::Char(' '));
    type_text(&mut app, "WORK");
    assert!(jump_results(&app).is_empty(), "words must match in order");
    for _ in 0.."WORK".len() + 1 {
        key(&mut app, KeyCode::Backspace);
    }
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    type_text(&mut app, "work farm");
    assert_eq!(jump_results(&app), ["farm"]);
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Jump to folder"), "{}", dump(&buf));
    render(&mut app, 30, 8);
    key(&mut app, KeyCode::Enter);
    assert!(app.overlay().is_none());
    assert_eq!(app.active_panel().cwd(), farm);

    ctrl(&mut app, 'g');
    assert!(
        !jump_results(&app).contains(&"farm".to_owned()),
        "the current folder is not a jump target"
    );
    key(&mut app, KeyCode::Esc);
    assert!(app.overlay().is_none());
}

#[test]
fn z_on_the_command_line_jumps_to_the_best_match() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["proj/", "proj/api/", "old/", "old/api-v1/"]);
    let mut app = app(root.path(), root.path());
    let api = root.path().join("proj/api");
    cd(&mut app, &root.path().join("old/api-v1"));
    cd(&mut app, &api);
    cd(&mut app, &root.path().join("proj"));
    cd(&mut app, &api);
    cd(&mut app, root.path());

    type_text(&mut app, "z api");
    let fx = key(&mut app, KeyCode::Enter);
    assert!(fx.is_empty(), "handled internally, not by the shell");
    assert_eq!(app.active_panel().cwd(), api);

    type_text(&mut app, "z ..");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_panel().cwd(), root.path().join("proj"));

    type_text(&mut app, "z zzz-nothing");
    key(&mut app, KeyCode::Enter);
    assert!(app.message().unwrap().text.contains("no directory matches"));

    fs::remove_dir(root.path().join("old/api-v1")).unwrap();
    type_text(&mut app, "z v1");
    key(&mut app, KeyCode::Enter);
    assert!(app.message().unwrap().text.contains("no longer exists"));
    assert!(
        app.frecency()
            .score(&root.path().join("old/api-v1"), u64::MAX)
            .is_none()
    );

    cd(&mut app, root.path());
    type_text(&mut app, "zi pro");
    key(&mut app, KeyCode::Enter);
    assert_eq!(jump_results(&app).first().map(String::as_str), Some("proj"));
}

#[test]
fn folder_history_spans_both_panels_and_sessions() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["l/", "r/", "x/"]);
    let data = tempfile::tempdir().unwrap();
    let mut app = app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    cd(&mut app, &root.path().join("l"));
    key(&mut app, KeyCode::Tab);
    cd(&mut app, &root.path().join("r"));
    cd(&mut app, &root.path().join("x"));
    key(&mut app, KeyCode::Tab);
    cd(&mut app, &root.path().join("x"));
    let history = app.folder_history().to_vec();
    assert_eq!(
        history.iter().filter(|p| p.ends_with("x")).count(),
        1,
        "deduplicated"
    );
    assert!(history.ends_with(&[root.path().join("r"), root.path().join("x")]));
    drop(app);

    let mut app = common::app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    assert!(app.folder_history().contains(&root.path().join("l")));
    assert!(app.folder_history().contains(&root.path().join("r")));
    fkey(&mut app, 12, KeyModifiers::ALT);
    let buf = render(&mut app, W, H);
    assert!(contains(&buf, "Folder history"));
}

#[test]
#[cfg_attr(
    windows,
    ignore = "hidden means a dot-name on Unix but a file attribute on Windows"
)]
fn tree_panel_navigates_and_sets_the_panel_directory() {
    let root = tempfile::tempdir().unwrap();
    let root_path = root.path().canonicalize().unwrap();
    populate(&root_path, &["a/", "a/inner/", "b/", "c/", ".hid/"]);
    let mut app = app(&root_path, &root_path);
    fkey(&mut app, 10, KeyModifiers::ALT);
    assert!(app.tree_view().is_some());
    assert!(
        pump_until(&mut app, WAIT, |a| a
            .tree_view()
            .is_some_and(|t| !t.tree().revealing())),
        "tree loads along the cwd"
    );
    let tree = app.tree_view().unwrap().tree();
    assert_eq!(tree.selected_path(), Some(root_path.as_path()));
    let names: Vec<&str> = tree.rows().map(|r| r.name).collect();
    for n in ["a", "b", "c", ".hid"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Tree"), "{}", dump(&buf));
    assert!(contains(&buf, "▾"), "{}", dump(&buf));
    render(&mut app, 30, 8);

    ctrl(&mut app, 'h');
    assert!(
        !app.tree_view()
            .unwrap()
            .tree()
            .rows()
            .any(|r| r.name == ".hid")
    );
    assert!(!app.active_panel().show_hidden());

    key(&mut app, KeyCode::Right); // into "a"
    assert_eq!(
        app.tree_view().unwrap().tree().selected_path(),
        Some(root_path.join("a").as_path())
    );
    key(&mut app, KeyCode::Right); // expand "a": read on a worker
    assert!(pump_until(&mut app, WAIT, |a| a
        .tree_view()
        .unwrap()
        .tree()
        .rows()
        .any(|r| r.name == "inner")));
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.tree_view().unwrap().search(), Some("i"));
    assert_eq!(
        app.tree_view().unwrap().tree().selected_path(),
        Some(root_path.join("a/inner").as_path())
    );
    key(&mut app, KeyCode::Enter);
    assert!(app.tree_view().is_none());
    assert_eq!(app.active_panel().cwd(), root_path.join("a/inner"));

    fkey(&mut app, 10, KeyModifiers::ALT);
    assert!(pump_until(&mut app, WAIT, |a| a
        .tree_view()
        .is_some_and(|t| !t.tree().revealing())));
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Left);
    fkey(&mut app, 10, KeyModifiers::ALT);
    assert!(app.tree_view().is_none());
    assert_eq!(app.active_panel().cwd(), root_path.join("a"));
}

#[test]
fn overlays_and_tree_render_at_any_size_and_take_pastes() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["some/", "some/deeper/", "other/"]);
    let mut app = app(root.path(), root.path());
    cd(&mut app, &root.path().join("some/deeper"));
    cd(&mut app, &root.path().join("other"));
    let sizes = [(80, 24), (30, 8), (12, 4), (3, 2), (1, 1)];

    ctrl(&mut app, 'g');
    app.handle_event(farm_tui::event::AppEvent::Paste("deep".into()));
    assert_eq!(jump_results(&app), ["deeper"], "paste goes into the query");
    assert!(app.command_line().is_empty());
    for (w, h) in sizes {
        render(&mut app, w, h);
    }
    key(&mut app, KeyCode::Esc);

    ctrl(&mut app, 'b');
    key(&mut app, KeyCode::Insert);
    key(&mut app, KeyCode::F(4));
    app.handle_event(farm_tui::event::AppEvent::Paste(
        "a label that is far too long to fit".into(),
    ));
    for (w, h) in sizes {
        render(&mut app, w, h);
    }
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.bookmarks().items()[0].label,
        "a label that is far too long to fit"
    );
    key(&mut app, KeyCode::Esc);

    fkey(&mut app, 10, KeyModifiers::ALT);
    pump_until(&mut app, WAIT, |a| {
        a.tree_view().is_some_and(|t| !t.tree().revealing())
    });
    for (w, h) in sizes {
        render(&mut app, w, h);
    }
    key(&mut app, KeyCode::Char('d'));
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Search: d"), "{}", dump(&buf));
}

#[test]
fn setting_aside_a_corrupt_state_file_keeps_an_older_backup() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    fs::write(data.path().join("bookmarks.toml.corrupt"), "older backup").unwrap();
    fs::write(data.path().join("bookmarks.toml"), "[[[ newer").unwrap();
    let app = app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    drop(app);
    let mut kept: Vec<String> = fs::read_dir(data.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().contains("corrupt"))
        .map(|p| fs::read_to_string(p).unwrap())
        .collect();
    kept.sort();
    assert_eq!(kept, ["[[[ newer", "older backup"]);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows bookmark backup gap; Windows gap, see PLAN.md"
)]
fn invalid_bookmark_entries_are_kept_in_a_backup_before_the_next_save() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let text = format!(
        "[[bookmark]]\npath = \"relative/typo\"\n\n[[bookmark]]\npath = \"{}\"\n",
        root.path().display()
    );
    fs::write(data.path().join("bookmarks.toml"), &text).unwrap();
    let mut app = app(root.path(), root.path()).with_data_dir(data.path().to_path_buf());
    assert_eq!(app.bookmarks().items().len(), 1);
    // Any change saves the list without the invalid entry.
    press(
        &mut app,
        KeyCode::Char('3'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    app.handle_event(farm_tui::event::AppEvent::Tick(std::time::Instant::now()));
    drop(app);
    assert!(
        fs::read_to_string(data.path().join("bookmarks.toml"))
            .unwrap()
            .contains("key = 3"),
        "the change was saved"
    );
    let backups: Vec<String> = fs::read_dir(data.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap() != "bookmarks.toml")
        .filter_map(|p| fs::read_to_string(p).ok())
        .collect();
    assert!(
        backups.iter().any(|b| b.contains("relative/typo")),
        "the hand-written entry survives somewhere: {backups:?}"
    );
}
