//! Config parser robustness: arbitrary and TOML-shaped input never panics,
//! and every diagnostic position lies inside the input.

use farm_core::config::{KeyChord, Parsed, default_config_text, parse, validate_date_format};
use proptest::prelude::*;

const THEMES: &[&str] = &["darcula", "dos"];

fn check(text: &str, parsed: &Parsed) {
    let lines = text.split('\n').count().max(1);
    for d in &parsed.diagnostics {
        if let Some((line, column)) = d.position {
            assert!(line >= 1 && line <= lines, "line {line} of {lines}: {d}");
            let len = text
                .split('\n')
                .nth(line - 1)
                .map_or(0, |l| l.chars().count());
            assert!(
                column >= 1 && column <= len + 1,
                "column {column} > {len}: {d}"
            );
        }
        assert!(!d.message.is_empty());
    }
}

/// Fragments that make syntactically interesting TOML when concatenated.
fn fragment() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("[ui]\n".to_owned()),
        Just("[jobs]\n".to_owned()),
        Just("[keys]\n".to_owned()),
        Just("[[associations]]\n".to_owned()),
        Just("[[highlight]]\n".to_owned()),
        Just("[[menu]]\n".to_owned()),
        Just("[ui.nested]\n".to_owned()),
        Just("theme = ".to_owned()),
        Just("date_format = ".to_owned()),
        Just("show_hidden = ".to_owned()),
        Just("default_sort = ".to_owned()),
        Just("mask = ".to_owned()),
        Just("action = ".to_owned()),
        Just("command = ".to_owned()),
        Just("fg = ".to_owned()),
        Just("key = ".to_owned()),
        Just("\"ctrl+r\" = ".to_owned()),
        Just("serial = ".to_owned()),
        Just("true\n".to_owned()),
        Just("1979-05-27T07:32:00Z\n".to_owned()),
        Just("{ command = \"x {file}\" }\n".to_owned()),
        Just("[1, \"a\", {b = 2}]\n".to_owned()),
        Just("'''\nmulti\n'''\n".to_owned()),
        Just("\"%Y-%m-%d\"\n".to_owned()),
        Just("\"%\"\n".to_owned()),
        Just("\"#ff00\"\n".to_owned()),
        Just("\"[a-\"\n".to_owned()),
        Just("# comment ünï\n".to_owned()),
        Just("=\n".to_owned()),
        Just("[".to_owned()),
        Just("\n".to_owned()),
        "[a-z_+#\"'=. \\[\\]{}\n%-]{0,12}",
        "\\PC{0,6}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn toml_shaped_input_never_panics(parts in prop::collection::vec(fragment(), 0..40)) {
        let text = parts.concat();
        let parsed = parse(&text, THEMES);
        check(&text, &parsed);
    }

    #[test]
    fn arbitrary_text_never_panics(text in "\\PC{0,200}") {
        let parsed = parse(&text, THEMES);
        check(&text, &parsed);
    }

    #[test]
    fn mutated_template_never_panics(cut in 0usize..4000, insert in "\\PC{0,8}") {
        let mut text = default_config_text(THEMES);
        let at = text.char_indices().map(|(i, _)| i).nth(cut).unwrap_or(text.len());
        text.insert_str(at, &insert);
        let parsed = parse(&text, THEMES);
        check(&text, &parsed);
    }

    #[test]
    fn chords_and_date_formats_never_panic(s in "\\PC{0,16}") {
        let _ = KeyChord::parse(&s);
        let _ = validate_date_format(&s);
    }
}
