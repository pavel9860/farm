//! Shell completion scripts for `farm --completions SHELL`, generated
//! from the option table in [`crate::cli`].

use crate::cli::{OPTIONS, OptionSpec, OptionValue, Shell};
use crate::theme::THEME_NAMES;

/// The completion script for `shell`.
pub fn script(shell: Shell) -> String {
    match shell {
        Shell::Bash => bash(),
        Shell::Zsh => zsh(),
        Shell::Fish => fish(),
    }
}

const SHELLS: &str = "bash zsh fish";

fn values(value: OptionValue) -> Option<String> {
    match value {
        OptionValue::Theme => Some(THEME_NAMES.join(" ")),
        OptionValue::Shell => Some(SHELLS.to_owned()),
        OptionValue::Flag | OptionValue::File => None,
    }
}

fn bash() -> String {
    let mut words: Vec<String> = Vec::new();
    let mut cases = String::new();
    for o in OPTIONS {
        words.push(format!("--{}", o.long));
        if let Some(c) = o.short {
            words.push(format!("-{c}"));
        }
        let reply = match o.value {
            OptionValue::Flag => continue,
            OptionValue::File => "compgen -f -- \"$cur\"".to_owned(),
            v => format!(
                "compgen -W \"{}\" -- \"$cur\"",
                values(v).unwrap_or_default()
            ),
        };
        cases.push_str(&format!(
            "        --{})\n            _farm_reply < <({reply})\n            return\n            ;;\n",
            o.long
        ));
    }
    format!(
        r#"# bash completion for farm
# One candidate per line: names with spaces or glob characters stay whole.
_farm_reply() {{
    COMPREPLY=()
    local line
    while IFS= read -r line; do
        COMPREPLY+=("$line")
    done
}}
_farm() {{
    local cur prev
    cur="${{COMP_WORDS[COMP_CWORD]}}"
    prev="${{COMP_WORDS[COMP_CWORD-1]}}"
    case "$prev" in
{cases}    esac
    if [[ "$cur" == -* ]]; then
        _farm_reply < <(compgen -W "{words}" -- "$cur")
    else
        _farm_reply < <(compgen -d -- "$cur")
    fi
}}
complete -o filenames -F _farm farm
"#,
        words = words.join(" ")
    )
}

/// Text safe inside a zsh `_arguments` description in single quotes.
fn zsh_text(text: &str) -> String {
    text.replace('\'', "'\\''")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(':', "\\:")
}

fn zsh_spec(o: &OptionSpec) -> String {
    let help = zsh_text(o.help);
    let action = match o.value {
        OptionValue::Flag => String::new(),
        OptionValue::File => ":file:_files".to_owned(),
        OptionValue::Theme => format!(":theme:({})", values(o.value).unwrap_or_default()),
        OptionValue::Shell => format!(":shell:({SHELLS})"),
    };
    let eq = if o.value == OptionValue::Flag {
        ""
    } else {
        "="
    };
    let exclusive = if o.exits { "(- *)" } else { "" };
    match o.short {
        Some(c) => format!("'{exclusive}'{{-{c},--{}}}'[{help}]{action}'", o.long),
        None => format!("'{exclusive}--{}{eq}[{help}]{action}'", o.long),
    }
}

fn zsh() -> String {
    let mut lines: Vec<String> = OPTIONS.iter().map(zsh_spec).collect();
    lines.push("'1:left panel directory:_files -/'".into());
    lines.push("'2:right panel directory:_files -/'".into());
    format!(
        "#compdef farm\n# zsh completion for farm\n_arguments -s \\\n  {}\n",
        lines.join(" \\\n  ")
    )
}

/// Text safe inside single quotes in fish.
fn fish_text(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "\\'")
}

fn fish() -> String {
    let mut out = String::from(
        "# fish completion for farm\n\
         complete -c farm -f -a '(__fish_complete_directories)'\n",
    );
    for o in OPTIONS {
        let mut line = format!("complete -c farm -l {}", o.long);
        if let Some(c) = o.short {
            line.push_str(&format!(" -s {c}"));
        }
        match o.value {
            OptionValue::Flag => {}
            OptionValue::File => line.push_str(" -r -F"),
            v => line.push_str(&format!(" -x -a '{}'", values(v).unwrap_or_default())),
        }
        line.push_str(&format!(" -d '{}'\n", fish_text(o.help)));
        out.push_str(&line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_script_names_every_option() {
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let text = script(shell);
            for o in OPTIONS {
                assert!(text.contains(o.long), "{shell:?} script lacks --{}", o.long);
            }
            assert!(text.contains("darcula"), "{shell:?} lacks theme names");
        }
    }

    #[test]
    #[cfg_attr(windows, ignore = "needs a POSIX bash")]
    fn bash_script_parses() {
        let Ok(out) = std::process::Command::new("bash")
            .arg("-n")
            .arg("-c")
            .arg(script(Shell::Bash))
            .output()
        else {
            return;
        };
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Completes `words` with the bash script in `dir`; `None` without bash.
    fn bash_complete(dir: &std::path::Path, words: &[&str]) -> Option<Vec<String>> {
        let words: Vec<String> = words.iter().map(|w| format!("'{w}'")).collect();
        let program = format!(
            "{}\ncd \"$1\" || exit 1\nCOMP_WORDS=({})\nCOMP_CWORD={}\n_farm\n\
             printf '%s\\n' \"${{COMPREPLY[@]}}\"",
            script(Shell::Bash),
            words.join(" "),
            words.len() - 1
        );
        let out = std::process::Command::new("bash")
            .arg("-c")
            .arg(program)
            .arg("bash")
            .arg(dir)
            .output()
            .ok()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut got: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        got.sort();
        Some(got)
    }

    #[test]
    #[cfg_attr(windows, ignore = "needs a POSIX bash")]
    fn bash_candidates_with_spaces_and_globs_stay_whole() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["my dir", "[ab]", "a", "b"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("x *.txt"), "").unwrap();
        let Some(got) = bash_complete(dir.path(), &["farm", "my"]) else {
            return;
        };
        assert_eq!(got, ["my dir"]);
        assert_eq!(bash_complete(dir.path(), &["farm", "["]).unwrap(), ["[ab]"]);
        assert_eq!(
            bash_complete(dir.path(), &["farm", "--cwd-file", "x"]).unwrap(),
            ["x *.txt"]
        );
        assert_eq!(
            bash_complete(dir.path(), &["farm", "--theme", "dar"]).unwrap(),
            ["darcula", "dark-umber"]
        );
    }

    #[test]
    fn zsh_specs_are_quoted() {
        let text = script(Shell::Zsh);
        assert!(text.starts_with("#compdef farm\n"));
        assert!(text.contains("'(- *)'{-h,--help}'[show help]'"), "{text}");
        assert!(text.contains("'--cwd-file=[on exit, write the active panel'\\''s"));
        assert!(text.contains("':file:_files'") || text.contains(":file:_files'"));
    }
}
