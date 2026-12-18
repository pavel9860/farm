//! The drive menu (Alt+F1 / Alt+F2): lists drives or mount points for one
//! panel and changes that panel, making it active.

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::app::{App, Overlay};
#[cfg(unix)]
use std::path::Path;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

fn drives_loaded(app: &App) -> bool {
    matches!(app.overlay(), Some(Overlay::Drives(m)) if !m.loading())
}

#[test]
fn alt_f1_and_alt_f2_target_the_left_and_right_panel() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["a/", "b/"]);
    let mut app = app(&root.path().join("a"), &root.path().join("b"));
    fkey(&mut app, 2, KeyModifiers::ALT);
    assert!(pump_until(&mut app, WAIT, drives_loaded));
    let Some(Overlay::Drives(menu)) = app.overlay() else {
        panic!("drive menu not open");
    };
    assert_eq!(menu.target(), 1);
    assert!(!menu.drives().is_empty());
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Right panel: drive"), "{}", dump(&buf));
    fkey(&mut app, 1, KeyModifiers::ALT);
    let buf = render(&mut app, 80, 24);
    assert!(contains(&buf, "Left panel: drive"), "{}", dump(&buf));
    key(&mut app, KeyCode::Esc);
    assert!(app.overlay().is_none());
    assert_eq!(app.active_panel().cwd(), root.path().join("a"));
}

#[cfg(unix)]
#[test]
fn choosing_an_entry_changes_that_panel_and_activates_it() {
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), &["a/", "b/"]);
    let mut app = app(&root.path().join("a"), &root.path().join("b"));
    fkey(&mut app, 2, KeyModifiers::ALT);
    assert!(pump_until(&mut app, WAIT, drives_loaded));
    let Some(Overlay::Drives(menu)) = app.overlay() else {
        panic!("drive menu not open");
    };
    let first = menu.drives()[0].clone();
    assert_eq!(first.path, Path::new("/"), "no home: / comes first");
    let hotkey = first.hotkey.expect("every entry has a key");
    press(&mut app, KeyCode::Char(hotkey), KeyModifiers::NONE);
    assert!(app.overlay().is_none());
    assert_eq!(app.active_panel().cwd(), Path::new("/"));
    assert_eq!(app.panel(0).cwd(), root.path().join("a"));
}
