//! A folder change slower than the UI wait keeps the old listing, lands on a
//! later tick, and can be cancelled with Esc.

use crate::common::*;
use crossterm::event::KeyCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn setup() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    farm_tui::app::App,
    Arc<AtomicBool>,
) {
    let l = tempfile::tempdir().unwrap();
    let r = tempfile::tempdir().unwrap();
    populate(l.path(), &["sub/", "a.txt"]);
    populate(&l.path().join("sub"), &["inner.txt"]);
    let mut a = app(l.path(), r.path());
    let hold = Arc::new(AtomicBool::new(true));
    a.hold_folder_reads(hold.clone());
    (l, r, a, hold)
}

#[test]
fn slow_change_keeps_old_listing_then_lands() {
    let (l, _r, mut a, hold) = setup();
    goto(&mut a, "sub");
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.active_panel().cwd(), l.path(), "old listing stays up");
    hold.store(false, Ordering::Release);
    let sub = l.path().join("sub");
    assert!(pump_until(&mut a, Duration::from_secs(5), |a| a
        .active_panel()
        .cwd()
        == sub));
    assert!(a.active_panel().entries().any(|e| e.name == "inner.txt"));
}

#[test]
fn esc_cancels_pending_change() {
    let (l, _r, mut a, hold) = setup();
    goto(&mut a, "sub");
    key(&mut a, KeyCode::Enter);
    key(&mut a, KeyCode::Esc);
    hold.store(false, Ordering::Release);
    pump_until(&mut a, Duration::from_millis(300), |_| false);
    assert_eq!(a.active_panel().cwd(), l.path());
}
