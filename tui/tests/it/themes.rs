//! The seven theme presets (six requested + Claude split into
//! light/dark) with truecolor->256/16-color degradation. Hex values
//! match the mockup widget built in this project's first session --
//! same visual language, now backed by real code, not redesigned.

use farm_tui::theme::{ColorCapability, Theme};
use ratatui::style::Color;

#[test]
fn dark_umber_matches_the_mockup_accent() {
    assert_eq!(Theme::dark_umber().accent, Color::Rgb(0xe0, 0xa9, 0x4f));
}

#[test]
fn darcula_matches_the_mockup_accent() {
    assert_eq!(Theme::darcula().accent, Color::Rgb(0xcc, 0x78, 0x32));
}

#[test]
fn claude_light_and_dark_share_the_same_accent() {
    // Both are the same "clay" brand accent, differing only in base
    // background -- matches the mockup's design, not a coincidence.
    assert_eq!(Theme::claude_light().accent, Theme::claude_dark().accent);
    assert_eq!(Theme::claude_light().accent, Color::Rgb(0xda, 0x77, 0x56));
}

#[test]
fn all_seven_presets_are_distinct_themes() {
    let all = [
        Theme::grayscale(),
        Theme::dark_umber(),
        Theme::darcula(),
        Theme::mac_console(),
        Theme::dos(),
        Theme::claude_light(),
        Theme::claude_dark(),
    ];
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn truecolor_capability_leaves_rgb_untouched() {
    let degraded = Theme::darcula().degrade(ColorCapability::Truecolor);
    assert_eq!(degraded.accent, Color::Rgb(0xcc, 0x78, 0x32));
}

#[test]
fn indexed256_degrades_pure_red_to_the_6x6x6_cube_index() {
    // Standard xterm 256-color cube: index = 16 + 36r + 6g + b, r/g/b in
    // 0..=5. Pure red (255,0,0) -> r=5,g=0,b=0 -> index 16+180 = 196.
    let mut theme = Theme::grayscale();
    theme.accent = Color::Rgb(255, 0, 0);
    let degraded = theme.degrade(ColorCapability::Indexed256);
    assert_eq!(degraded.accent, Color::Indexed(196));
}

#[test]
fn basic16_degrades_pure_red_to_light_red_not_dim_red() {
    // (255,0,0) is the standard "bright/light red" ANSI color, distance 0
    // from LightRed and distance >0 from the dimmer Red -- nearest-
    // neighbor must pick LightRed, not just "a red".
    let mut theme = Theme::grayscale();
    theme.accent = Color::Rgb(255, 0, 0);
    let degraded = theme.degrade(ColorCapability::Basic16);
    assert_eq!(degraded.accent, Color::LightRed);
}

#[test]
fn basic16_degrades_near_black_to_black() {
    let mut theme = Theme::grayscale();
    theme.accent = Color::Rgb(10, 8, 12);
    let degraded = theme.degrade(ColorCapability::Basic16);
    assert_eq!(degraded.accent, Color::Black);
}
