//! CFG-001: the TOML config file — schema, defaults, diagnostics.

use farm_core::associate::Association;
use farm_core::config::{
    ACTIONS, Config, ConfigColor, Key, KeyChord, Severity, default_config_text, load, parse,
};
use farm_core::sort::SortKey;
use farm_core::view::ViewMode;
use std::ffi::OsStr;

const THEMES: &[&str] = &["darcula", "dark-umber", "dos"];

fn errors(text: &str) -> Vec<(usize, usize, String)> {
    parse(text, THEMES)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (l, c) = d.position.expect("position");
            (l, c, d.message)
        })
        .collect()
}

#[test]
fn empty_file_gives_defaults() {
    let parsed = parse("", THEMES);
    assert!(parsed.diagnostics.is_empty());
    let c = parsed.config;
    assert_eq!(c, Config::default());
    assert_eq!(c.ui.theme, "darcula");
    assert_eq!(c.ui.date_format, "%Y-%m-%d %H:%M");
    assert!(!c.ui.show_hidden);
    assert_eq!(c.ui.default_view, ViewMode::Full);
    assert_eq!(c.ui.default_sort.key, SortKey::Name);
    assert!(c.ui.confirm_delete && c.ui.confirm_trash);
    assert!(!c.ui.quick_view_on_start);
    assert!(c.jobs.serial);
    assert!(c.associations.is_empty() && c.highlight.is_empty());
    assert!(c.menu.is_empty() && c.keys.is_empty());
}

#[test]
fn ui_and_jobs_sections_apply() {
    let parsed = parse(
        r#"
[ui]
theme = "DOS"
date_format = "%d.%m.%y %H:%M"
show_hidden = true
default_view = "brief"
default_sort = "mtime"
sort_reverse = true
confirm_delete = false
confirm_trash = false
quick_view_on_start = true

[jobs]
serial = false
"#,
        THEMES,
    );
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let ui = parsed.config.ui;
    assert_eq!(ui.theme, "dos");
    assert_eq!(ui.date_format, "%d.%m.%y %H:%M");
    assert!(ui.show_hidden);
    assert_eq!(ui.default_view, ViewMode::Brief);
    assert_eq!(ui.default_sort.key, SortKey::Modified);
    assert!(ui.default_sort.reverse);
    assert!(!ui.confirm_delete && !ui.confirm_trash);
    assert!(ui.quick_view_on_start);
    assert!(!parsed.config.jobs.serial);
}

#[test]
fn associations_keep_order_and_action_kinds() {
    let parsed = parse(
        r#"
[[associations]]
mask = "*.md,*.txt"
action = "view"

[[associations]]
mask = "*.pdf"
action = "System"

[[associations]]
mask = "*.md"
action = { command = "glow {file}" }
"#,
        THEMES,
    );
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let rules = &parsed.config.associations;
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0].association, Association::InternalViewer);
    assert!(rules[0].mask.matches(OsStr::new("a.TXT")));
    assert_eq!(rules[1].association, Association::SystemDefault);
    assert_eq!(
        rules[2].association,
        Association::ExternalCommand("glow {file}".into())
    );
}

#[test]
fn highlight_rules_parse_colours() {
    let parsed = parse(
        r##"
[[highlight]]
mask = "*.rs"
fg = "#dea584"

[[highlight]]
mask = "*.zip"
fg = "bright-red"
bold = true

[[highlight]]
mask = "*.tmp"
bold = true
"##,
        THEMES,
    );
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let h = &parsed.config.highlight;
    assert_eq!(h.len(), 3);
    assert_eq!(h[0].fg, Some(ConfigColor::Rgb(0xde, 0xa5, 0x84)));
    assert!(!h[0].bold);
    assert_eq!(h[1].fg, Some(ConfigColor::Ansi(9)));
    assert!(h[1].bold);
    assert_eq!(h[2].fg, None);
}

#[test]
fn menu_entries_default_label_and_dedupe_keys() {
    let parsed = parse(
        r#"
[[menu]]
key = "1"
label = "Disk usage"
command = "du -sh {files}"
confirm = true

[[menu]]
key = "1"
command = "ls -l"

[[menu]]
key = "Z"
command = "echo {name}"
"#,
        THEMES,
    );
    let m = &parsed.config.menu;
    assert_eq!(m.len(), 3);
    assert_eq!(m[0].key, Some('1'));
    assert_eq!(m[0].label, "Disk usage");
    assert!(m[0].confirm);
    assert_eq!(
        m[1].key, None,
        "duplicate key is dropped from the later entry"
    );
    assert_eq!(m[1].label, "ls -l");
    assert_eq!(m[2].key, Some('z'));
    let warnings: Vec<_> = parsed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].position.map(|p| p.0), Some(8));
}

#[test]
fn keys_parse_into_validated_chords() {
    let parsed = parse(
        r#"
[keys]
"ctrl+r" = "refresh"
"F2" = "user_menu"
"shift+F5" = "none"
"#,
        THEMES,
    );
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let keys = &parsed.config.keys;
    assert_eq!(keys.len(), 3);
    let f2 = keys.iter().find(|b| b.action == "user_menu").unwrap();
    assert_eq!(f2.chord, KeyChord::parse("f2").unwrap());
    assert_eq!(f2.chord.key, Key::F(2));
    for b in keys {
        assert!(ACTIONS.contains(&b.action));
    }
}

#[test]
fn invalid_values_are_errors_with_positions_and_the_rest_applies() {
    let text = r#"[ui]
theme = "neon"
show_hidden = "yes"
date_format = "%Y-%Q"
default_view = "tree"
confirm_trash = false

[keys]
"ctrl+r" = "reload"
"r" = "refresh"
"ctrl+x" = "quit"
"#;
    let errs = errors(text);
    let at: Vec<(usize, usize)> = errs.iter().map(|(l, c, _)| (*l, *c)).collect();
    assert_eq!(
        at,
        vec![(2, 9), (3, 15), (4, 15), (5, 16), (9, 12), (10, 1)]
    );
    assert!(errs[0].2.contains("unknown theme `neon`"), "{}", errs[0].2);
    assert!(errs[0].2.contains("darcula, dark-umber, dos"));
    assert!(errs[1].2.contains("true or false"));
    assert!(errs[4].2.contains("unknown action `reload`"));
    assert!(errs[5].2.contains("ctrl or alt"));
    let c = parse(text, THEMES).config;
    assert_eq!(c.ui.theme, "darcula");
    assert!(!c.ui.show_hidden);
    assert_eq!(c.ui.date_format, "%Y-%m-%d %H:%M");
    assert_eq!(c.ui.default_view, ViewMode::Full);
    assert!(!c.ui.confirm_trash, "valid settings next to bad ones apply");
    assert_eq!(c.keys.len(), 1);
    assert_eq!(c.keys[0].action, "quit");
}

#[test]
fn unknown_keys_and_sections_are_warnings() {
    let parsed = parse(
        "[ui]\nshow_hiden = true\n\n[panels]\nx = 1\n\n[[menu]]\ncommand = \"ls\"\ncolour = 3\n",
        THEMES,
    );
    assert!(!parsed.has_errors());
    let w: Vec<_> = parsed
        .diagnostics
        .iter()
        .map(|d| (d.severity, d.position.map(|p| p.0)))
        .collect();
    assert_eq!(
        w,
        vec![
            (Severity::Warning, Some(2)),
            (Severity::Warning, Some(4)),
            (Severity::Warning, Some(9)),
        ]
    );
    assert_eq!(parsed.config.menu.len(), 1);
}

#[test]
fn bad_rules_are_dropped_individually() {
    let parsed = parse(
        r##"
[[associations]]
mask = "[a-"
action = "view"

[[associations]]
action = "view"

[[associations]]
mask = "*.x"
action = "run"

[[associations]]
mask = "*.y"
action = { command = "" }

[[associations]]
mask = "*.ok"
action = "system"

[[highlight]]
mask = "*.c"
fg = "purple"

[[highlight]]
mask = "*.h"

[[menu]]
label = "no command"

[[menu]]
key = "ab"
command = "echo\nrm"

[[menu]]
command = "true"
"##,
        THEMES,
    );
    let c = &parsed.config;
    assert_eq!(c.associations.len(), 1);
    assert!(c.associations[0].mask.matches(OsStr::new("a.ok")));
    assert!(c.highlight.is_empty());
    assert_eq!(c.menu.len(), 1);
    assert_eq!(c.menu[0].command, "true");
    let errors = parsed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = parsed.diagnostics.len() - errors;
    assert_eq!((errors, warnings), (8, 1), "{:#?}", parsed.diagnostics);
}

#[test]
fn wrong_section_types_are_errors() {
    let parsed = parse(
        "ui = 3\nassociations = \"x\"\n[menu]\ncommand = \"ls\"\n",
        THEMES,
    );
    let lines: Vec<_> = parsed
        .diagnostics
        .iter()
        .map(|d| (d.severity, d.position.map(|p| p.0)))
        .collect();
    assert_eq!(
        lines,
        vec![
            (Severity::Error, Some(1)),
            (Severity::Error, Some(2)),
            (Severity::Error, Some(3)),
        ]
    );
}

#[test]
fn syntax_errors_give_defaults_and_positions() {
    let parsed = parse(
        "[ui]\nshow_hidden = true\ntheme = \"dos\nconfirm_trash = false\n",
        THEMES,
    );
    assert!(parsed.has_errors());
    assert_eq!(parsed.config, Config::default());
    let first = &parsed.diagnostics[0];
    assert_eq!(first.position.map(|p| p.0), Some(3));
    assert!(first.to_string().starts_with("line 3, column "));
}

#[test]
fn positions_count_characters_not_bytes() {
    let errs = errors("[ui]\n#ünïcödé\ntheme = \"ünknown\"\n");
    assert_eq!((errs[0].0, errs[0].1), (3, 9));
    let errs = errors("[ui]\ntheme = 'x'  ;\n");
    assert_eq!(errs[0].0, 2);
}

#[test]
fn default_template_parses_to_the_defaults() {
    let text = default_config_text(THEMES);
    let parsed = parse(&text, THEMES);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.config, Config::default());
    assert!(text.contains("darcula, dark-umber, dos"));
    for action in ACTIONS {
        assert!(text.contains(action), "template lists {action}");
    }
    for p in [
        "{file}", "{files}", "{name}", "{stem}", "{ext}", "{dir}", "{other}",
    ] {
        assert!(text.contains(p), "template documents {p}");
    }
}

#[test]
fn template_examples_are_valid_when_uncommented() {
    let text: String = default_config_text(THEMES)
        .lines()
        .map(|l| l.strip_prefix("# ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = parse(&text, THEMES);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let c = parsed.config;
    assert_eq!(c.associations.len(), 3);
    assert_eq!(c.highlight.len(), 2);
    assert_eq!(c.menu.len(), 2);
    assert_eq!(c.keys.len(), 2);
}

#[test]
fn load_handles_missing_unreadable_and_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let missing = load(&dir.path().join("none.toml"), THEMES);
    assert_eq!(missing, Default::default());

    let as_dir = load(dir.path(), THEMES);
    assert!(as_dir.has_errors());
    assert_eq!(as_dir.config, Config::default());

    let big = dir.path().join("big.toml");
    std::fs::write(&big, vec![b'#'; 2 << 20]).unwrap();
    assert!(load(&big, THEMES).has_errors());

    let binary = dir.path().join("bin.toml");
    std::fs::write(&binary, [0xff, 0xfe, b'\n']).unwrap();
    let parsed = load(&binary, THEMES);
    assert!(parsed.diagnostics[0].message.contains("UTF-8"));

    let good = dir.path().join("good.toml");
    std::fs::write(&good, "[jobs]\nserial = false\n").unwrap();
    assert!(!load(&good, THEMES).config.jobs.serial);
}
