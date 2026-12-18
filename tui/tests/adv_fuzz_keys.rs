//! Property test: any key/resize/tick sequence leaves the app renderable.
//! Effects are returned by `handle_event`, never executed here, so the
//! temp directory is the only thing the sequence can touch.

mod common;
use common::*;
use crossterm::event::{KeyCode, KeyModifiers};
use farm_tui::event::AppEvent;
use proptest::prelude::*;
use std::time::Instant;

#[derive(Debug, Clone)]
enum Step {
    Key(KeyCode, u8),
    Resize(u16, u16),
    Tick,
}

fn code() -> impl Strategy<Value = KeyCode> {
    prop_oneof![
        (1u8..=12).prop_map(KeyCode::F),
        proptest::sample::select(vec![
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Tab,
            KeyCode::Backspace,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Delete,
            KeyCode::Insert,
        ]),
        proptest::sample::select(vec![
            'a', 'z', ' ', '/', '*', '+', '-', '.', 'ж', '日', '\u{301}', '😀'
        ])
        .prop_map(KeyCode::Char),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        8 => (code(), 0u8..8).prop_map(|(c, m)| Step::Key(c, m)),
        1 => (1u16..140, 1u16..50).prop_map(|(w, h)| Step::Resize(w, h)),
        1 => Just(Step::Tick),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn random_input_never_panics_and_always_renders(steps in proptest::collection::vec(step(), 1..60)) {
        let dir = tempfile::tempdir().unwrap();
        populate(dir.path(), &["a.txt", "日本語.txt", "sub/", "sub/x.md", ".hidden"]);
        let mut app = app(dir.path(), dir.path());
        let (mut w, mut h) = (W, H);
        for s in steps {
            match s {
                Step::Key(c, m) => {
                    let mut mods = KeyModifiers::NONE;
                    if m & 1 != 0 { mods |= KeyModifiers::CONTROL; }
                    if m & 2 != 0 { mods |= KeyModifiers::ALT; }
                    if m & 4 != 0 { mods |= KeyModifiers::SHIFT; }
                    app.handle_event(AppEvent::key(c, mods));
                }
                Step::Resize(nw, nh) => { w = nw; h = nh; }
                Step::Tick => { app.handle_event(AppEvent::Tick(Instant::now())); }
            }
            let buf = render(&mut app, w, h);
            prop_assert_eq!((buf.area.width, buf.area.height), (w, h));
        }
    }
}
