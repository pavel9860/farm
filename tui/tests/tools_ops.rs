//! Folder compare and sync, checksums, attributes and link creation
//! through app events.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain

mod common;

use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_core::checksum::VerifyStatus;
use farm_core::compare::sync::SyncAction;
use farm_tui::app::App;
use farm_tui::app::dialog::Dialog;
use farm_tui::app::tools::Tool;
#[cfg(unix)]
use farm_tui::app::tools::attrs::{AttrsPhase, Tri};
use farm_tui::app::tools::checksum::{ChecksumPhase, VerifyPhase};
use farm_tui::event::AppEvent;
use filetime::{FileTime, set_file_mtime};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

const NONE: KeyModifiers = KeyModifiers::NONE;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const T0: i64 = 1_700_000_000;

fn tick_until(app: &mut App, done: impl Fn(&App) -> bool) {
    assert!(pump_until(app, Duration::from_secs(10), done), "timed out");
}

fn file(dir: &Path, name: &str, content: &str, mtime: i64) {
    fs::write(dir.join(name), content).unwrap();
    set_file_mtime(dir.join(name), FileTime::from_unix_time(mtime, 0)).unwrap();
}

fn selected(app: &App, i: usize) -> BTreeSet<String> {
    let panel = app.panel(i);
    panel
        .entries()
        .filter(|e| panel.is_selected(e))
        .map(|e| e.name.clone())
        .collect()
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// Opens F9 → Commands and picks the entry whose label starts with
/// `label`.
fn command(app: &mut App, label: &str) {
    fkey(app, 9, NONE);
    key(app, KeyCode::End);
    key(app, KeyCode::Up);
    key(app, KeyCode::Enter);
    let Some(Dialog::Menu(menu)) = app.dialog() else {
        panic!("no commands menu");
    };
    let index = menu
        .items
        .iter()
        .position(|(l, _)| l.starts_with(label))
        .unwrap_or_else(|| panic!("no command {label}"));
    for _ in 0..index {
        key(app, KeyCode::Down);
    }
    key(app, KeyCode::Enter);
}

struct Pair {
    _tmp: tempfile::TempDir,
    l: std::path::PathBuf,
    r: std::path::PathBuf,
}

fn pair() -> Pair {
    let tmp = tempfile::tempdir().unwrap();
    let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
    fs::create_dir(&l).unwrap();
    fs::create_dir(&r).unwrap();
    file(&l, "only-left", "x", T0);
    file(&r, "only-right", "x", T0);
    file(&l, "newer-left", "new", T0 + 60);
    file(&r, "newer-left", "old", T0);
    file(&l, "newer-right", "old", T0);
    file(&r, "newer-right", "new", T0 + 60);
    file(&l, "same", "same", T0);
    file(&r, "same", "same", T0);
    file(&l, "differs", "abcd", T0);
    file(&r, "differs", "abc", T0);
    Pair { _tmp: tmp, l, r }
}

#[test]
fn compare_selects_what_is_missing_or_newer_on_each_side() {
    let p = pair();
    let mut app = app(&p.l, &p.r);
    press(&mut app, KeyCode::F(9), CTRL);
    tick_until(&mut app, |a| a.tool().is_none());
    assert_eq!(
        selected(&app, 0),
        set(["differs", "newer-left", "only-left"])
    );
    assert_eq!(
        selected(&app, 1),
        set(["differs", "newer-right", "only-right"])
    );
    let text = &app.message().unwrap().text;
    assert!(
        text.contains("1 only left") && text.contains("1 different"),
        "{text}"
    );
}

#[test]
fn compare_by_content_from_the_menu() {
    let p = pair();
    file(&p.l, "touched", "same bytes", T0 + 100);
    file(&p.r, "touched", "same bytes", T0);
    let mut app = app(&p.l, &p.r);
    command(&mut app, "Compare folders…");
    assert!(matches!(app.dialog(), Some(Dialog::Form(_))));
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, |a| a.tool().is_none());
    assert!(!selected(&app, 0).contains("touched"), "equal content");
    assert!(selected(&app, 0).contains("newer-left"));
}

#[test]
fn compare_refuses_the_same_folder() {
    let p = pair();
    let mut app = app(&p.l, &p.l);
    press(&mut app, KeyCode::F(9), CTRL);
    assert!(app.tool().is_none());
    assert!(app.message().unwrap().error);
}

#[test]
fn sync_preview_then_jobs() {
    let p = pair();
    let mut app = app(&p.l, &p.r);
    command(&mut app, "Synchronize");
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, |a| matches!(a.tool(), Some(Tool::Sync(_))));
    let Some(Tool::Sync(d)) = app.tool() else {
        unreachable!()
    };
    let rows: Vec<(String, Option<SyncAction>)> = d
        .items
        .iter()
        .map(|i| (i.rel.to_string_lossy().into_owned(), i.action))
        .collect();
    assert_eq!(
        rows,
        [
            ("differs".to_string(), None),
            ("newer-left".to_string(), Some(SyncAction::CopyToRight)),
            ("newer-right".to_string(), Some(SyncAction::CopyToLeft)),
            ("only-left".to_string(), Some(SyncAction::CopyToRight)),
            ("only-right".to_string(), Some(SyncAction::CopyToLeft)),
        ]
    );
    let text = lines(&render(&mut app, 100, 20)).join("\n");
    assert!(
        text.contains("2 to the right · 2 to the left · 0 to trash"),
        "{text}"
    );
    // Copy "differs" to the right; "only-right": copy → trash → skip.
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_none());
    tick_until(&mut app, |a| a.tracker().active_count() == 0);
    let read = |d: &Path, n: &str| fs::read_to_string(d.join(n)).ok();
    assert_eq!(read(&p.r, "differs").as_deref(), Some("abcd"));
    assert_eq!(read(&p.r, "newer-left").as_deref(), Some("new"));
    assert_eq!(read(&p.l, "newer-right").as_deref(), Some("new"));
    assert_eq!(read(&p.r, "only-left").as_deref(), Some("x"));
    assert_eq!(read(&p.l, "only-right"), None, "skipped");
    assert_eq!(
        read(&p.r, "only-right").as_deref(),
        Some("x"),
        "nothing deleted"
    );
}

#[test]
fn sync_one_way_trashes_orphans_only_when_asked() {
    let p = pair();
    let mut app = app(&p.l, &p.r);
    command(&mut app, "Synchronize");
    key(&mut app, KeyCode::Char(' '));
    for _ in 0..3 {
        key(&mut app, KeyCode::Tab);
    }
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, |a| matches!(a.tool(), Some(Tool::Sync(_))));
    let Some(Tool::Sync(d)) = app.tool() else {
        unreachable!()
    };
    let action = |name: &str| {
        d.items
            .iter()
            .find(|i| i.rel.as_os_str() == name)
            .and_then(|i| i.action)
    };
    assert_eq!(action("only-right"), Some(SyncAction::TrashRight));
    assert_eq!(action("newer-right"), None);
    assert_eq!(action("only-left"), Some(SyncAction::CopyToRight));
}

fn hex_of(app: &App) -> Vec<String> {
    match app.tool() {
        Some(Tool::Checksum(t)) => match &t.phase {
            ChecksumPhase::Done { results, .. } => results
                .iter()
                .map(|(_, h)| h.clone().unwrap_or_default())
                .collect(),
            ChecksumPhase::Running { .. } => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn checksum_done(app: &App) -> bool {
    matches!(app.tool(), Some(Tool::Checksum(t)) if matches!(t.phase, ChecksumPhase::Done { .. }))
}

#[test]
fn checksum_copy_save_and_verify() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join("abc.txt"), "abc").unwrap();
    fs::write(d.join("empty"), "").unwrap();
    fs::create_dir(d.join("folder")).unwrap();
    let mut app = app(d, d);
    key(&mut app, KeyCode::Char('*'));
    command(&mut app, "Checksum");
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, checksum_done);
    assert_eq!(
        hex_of(&app),
        [
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ]
    );
    let text = lines(&render(&mut app, 100, 20)).join("\n");
    assert!(text.contains("1 folder(s) skipped"), "{text}");
    // F2 saves in sha256sum format; the name is prefilled.
    key(&mut app, KeyCode::F(2));
    let Some(Dialog::Form(form)) = app.dialog() else {
        panic!("no save dialog");
    };
    let name = form.text(0).to_owned();
    let expected = format!("{}.sha256", d.file_name().unwrap().to_string_lossy());
    assert_eq!(name, expected);
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_none());
    let saved = fs::read_to_string(d.join(&name)).unwrap();
    assert_eq!(
        saved,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  abc.txt\n\
         e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  empty\n"
    );
    assert_eq!(
        cursor_name(&app),
        name,
        "the cursor lands on the saved file"
    );

    // Verify it, then corrupt a file and verify again.
    let verify = |app: &mut App| -> Vec<VerifyStatus> {
        command(app, "Verify");
        tick_until(
            app,
            |a| matches!(a.tool(), Some(Tool::Verify(t)) if matches!(t.phase, VerifyPhase::Done { .. })),
        );
        let Some(Tool::Verify(t)) = app.tool() else {
            unreachable!()
        };
        let VerifyPhase::Done { lines, .. } = &t.phase else {
            unreachable!()
        };
        let out = lines.iter().map(|l| l.1.clone()).collect();
        key(app, KeyCode::Esc);
        out
    };
    key(&mut app, KeyCode::Char('*'));
    key(&mut app, KeyCode::Char('*'));
    assert_eq!(verify(&mut app), [VerifyStatus::Ok, VerifyStatus::Ok]);
    fs::write(d.join("empty"), "no longer empty").unwrap();
    fs::remove_file(d.join("abc.txt")).unwrap();
    app.handle_event(AppEvent::Key(crossterm::event::KeyEvent::new(
        KeyCode::Char('r'),
        CTRL,
    )));
    goto(&mut app, &name);
    assert_eq!(
        verify(&mut app),
        [VerifyStatus::Missing, VerifyStatus::Failed]
    );
}

#[test]
fn checksum_hash_goes_to_the_command_line() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("abc.txt"), "abc").unwrap();
    let mut app = app(tmp.path(), tmp.path());
    goto(&mut app, "abc.txt");
    command(&mut app, "Checksum");
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    tick_until(&mut app, checksum_done);
    key(&mut app, KeyCode::Enter);
    assert!(app.tool().is_none());
    assert_eq!(
        app.command_line().text(),
        "900150983cd24fb0d6963f7d28e17f72"
    );
}

#[test]
fn verify_needs_a_checksum_file_under_the_cursor() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("plain.txt"), "x").unwrap();
    let mut app = app(tmp.path(), tmp.path());
    goto(&mut app, "plain.txt");
    command(&mut app, "Verify");
    assert!(app.tool().is_none());
    assert!(app.message().unwrap().error);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn editing(app: &App) -> bool {
        matches!(app.tool(), Some(Tool::Attrs(t)) if matches!(t.phase, AttrsPhase::Edit(_)))
    }

    #[test]
    fn attributes_apply_only_changed_bits() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        fs::write(d.join("a"), "a").unwrap();
        fs::write(d.join("b"), "b").unwrap();
        fs::set_permissions(d.join("a"), fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(d.join("b"), fs::Permissions::from_mode(0o600)).unwrap();
        let mut app = app(d, d);
        key(&mut app, KeyCode::Char('*'));
        ctrl(&mut app, 'a');
        tick_until(&mut app, editing);
        {
            let Some(Tool::Attrs(t)) = app.tool() else {
                unreachable!()
            };
            let AttrsPhase::Edit(dialog) = &t.phase else {
                unreachable!()
            };
            assert_eq!(&dialog.bits[..3], &[Tri::On, Tri::On, Tri::Off]);
            assert_eq!(dialog.bits[3], Tri::Mixed, "group read differs");
            assert_eq!(dialog.bits[6], Tri::Mixed, "others read differs");
            assert_eq!(dialog.count, 2);
        }
        let text = lines(&render(&mut app, 80, 24)).join("\n");
        assert!(text.contains("[?]") && text.contains("Execute"), "{text}");
        // Focus "others execute" (index 8) and turn it on; leave the
        // mixed bits alone.
        for _ in 0..8 {
            key(&mut app, KeyCode::Right);
        }
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Enter);
        tick_until(&mut app, |a| a.tool().is_none());
        assert_eq!(mode(&d.join("a")), 0o645);
        assert_eq!(mode(&d.join("b")), 0o601);
    }

    #[test]
    fn attributes_mtime_and_mixed_cycle() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        fs::write(d.join("f"), "f").unwrap();
        fs::set_permissions(d.join("f"), fs::Permissions::from_mode(0o640)).unwrap();
        let mut app = app(d, d);
        goto(&mut app, "f");
        ctrl(&mut app, 'a');
        tick_until(&mut app, editing);
        // Tab to the time field, replace it.
        for _ in 0..12 {
            key(&mut app, KeyCode::Tab);
        }
        for _ in 0..30 {
            key(&mut app, KeyCode::Backspace);
        }
        type_text(&mut app, "2001-02-03 04:05:06");
        key(&mut app, KeyCode::Enter);
        tick_until(&mut app, |a| a.tool().is_none());
        let mtime = fs::metadata(d.join("f")).unwrap().modified().unwrap();
        let local = chrono::DateTime::<chrono::Local>::from(mtime);
        assert_eq!(
            local.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2001-02-03 04:05:06"
        );
        assert_eq!(mode(&d.join("f")), 0o640, "mode untouched");
        // A malformed time is refused in the dialog.
        ctrl(&mut app, 'a');
        tick_until(&mut app, editing);
        for _ in 0..12 {
            key(&mut app, KeyCode::Tab);
        }
        type_text(&mut app, "x");
        key(&mut app, KeyCode::Enter);
        assert!(editing(&app));
        key(&mut app, KeyCode::Esc);
        assert!(app.tool().is_none());
    }

    #[test]
    fn link_creation_with_each_kind() {
        fn walk(p: &Path) -> Vec<String> {
            let mut v = Vec::new();
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                v.push(e.path().display().to_string());
                if e.path().is_dir() {
                    v.extend(walk(&e.path()));
                }
            }
            v
        }
        let tmp = tempfile::tempdir().unwrap();
        let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
        fs::create_dir(&l).unwrap();
        fs::create_dir(&r).unwrap();
        fs::write(l.join("target"), "t").unwrap();
        let mut app = app(&l, &r);
        goto(&mut app, "target");
        press(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        let Some(Dialog::Form(form)) = app.dialog() else {
            panic!("no link dialog");
        };
        assert_eq!(form.text(0), r.join("target").to_string_lossy());
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            fs::read_link(r.join("target")).unwrap(),
            Path::new("../l/target")
        );
        assert!(app.panel(1).entries().any(|e| e.name == "target"));

        press(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        for _ in 0..300 {
            key(&mut app, KeyCode::Backspace);
        }
        type_text(&mut app, "hard");
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Left);
        key(&mut app, KeyCode::Enter);
        let shown = match app.dialog() {
            Some(Dialog::Message(m)) => format!("message: {m:?}"),
            Some(_) => "form still open".to_string(),
            None => "no dialog".to_string(),
        };
        let ino = |p: &Path| {
            fs::metadata(p)
                .unwrap_or_else(|e| {
                    panic!(
                        "{}: {e}; tmp holds {:?}; {shown}",
                        p.display(),
                        walk(tmp.path())
                    )
                })
                .ino()
        };
        assert_eq!(
            ino(&l.join("hard")),
            ino(&l.join("target")),
            "relative to the active panel"
        );

        press(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        key(&mut app, KeyCode::Enter);
        assert!(
            matches!(app.dialog(), Some(Dialog::Message(m)) if m.error),
            "an existing link is not replaced"
        );
    }
}
