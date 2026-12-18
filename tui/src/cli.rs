//! Command-line arguments.

use std::ffi::OsString;
use std::path::PathBuf;

/// Usage text printed by `--help` and after argument errors.
pub const USAGE: &str = "\
usage: farm [LEFT] [RIGHT] [--theme NAME] [--cwd-file PATH]
       farm --check-config | --print-default-config | --completions SHELL

  LEFT, RIGHT       directories for the left and right panel (default: .)
  --theme NAME      colour theme (also FARM_THEME); one of:
                    darcula dark-umber grayscale mac-console dos
                    claude-light claude-dark
  --cwd-file PATH   on exit, write the active panel's directory to PATH
  --check-config    validate the config file ($FARM_CONFIG or the platform
                    location) and exit with 1 if it has errors
  --print-default-config
                    print the commented default config file
  --completions SHELL
                    print a completion script for bash, zsh or fish
  -h, --help        show this help
  -V, --version     show the version";

/// Parsed arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    /// Left panel directory.
    pub left: Option<PathBuf>,
    /// Right panel directory.
    pub right: Option<PathBuf>,
    /// `--theme` value.
    pub theme: Option<String>,
    /// `--cwd-file` value.
    pub cwd_file: Option<PathBuf>,
}

/// What the arguments ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start the UI.
    Run(Cli),
    /// Print usage.
    Help,
    /// Print the version.
    Version,
    /// Validate the config file.
    CheckConfig,
    /// Print the commented default config.
    PrintDefaultConfig,
    /// Print a shell completion script.
    Completions(Shell),
}

/// A shell `--completions` writes a script for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// GNU bash.
    Bash,
    /// Z shell.
    Zsh,
    /// fish.
    Fish,
}

impl Shell {
    /// The shell called `name` (`bash`, `zsh`, `fish`).
    pub fn from_name(name: &str) -> Option<Shell> {
        match name {
            "bash" => Some(Shell::Bash),
            "zsh" => Some(Shell::Zsh),
            "fish" => Some(Shell::Fish),
            _ => None,
        }
    }
}

/// What an option's value is, for completion scripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionValue {
    /// The option takes no value.
    Flag,
    /// A theme name.
    Theme,
    /// A file path.
    File,
    /// A shell name.
    Shell,
}

/// One command-line option: long name, short name, value, description.
#[derive(Debug, Clone, Copy)]
pub struct OptionSpec {
    /// Long name without the dashes.
    pub long: &'static str,
    /// Short name, if any.
    pub short: Option<char>,
    /// The value it takes.
    pub value: OptionValue,
    /// One-line description.
    pub help: &'static str,
    /// Whether the option makes farm print something and exit.
    pub exits: bool,
}

/// Every option [`parse`] accepts (besides `--`).
pub const OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        long: "theme",
        short: None,
        value: OptionValue::Theme,
        help: "colour theme",
        exits: false,
    },
    OptionSpec {
        long: "cwd-file",
        short: None,
        value: OptionValue::File,
        help: "on exit, write the active panel's directory to this file",
        exits: false,
    },
    OptionSpec {
        long: "check-config",
        short: None,
        value: OptionValue::Flag,
        help: "validate the config file and exit",
        exits: true,
    },
    OptionSpec {
        long: "print-default-config",
        short: None,
        value: OptionValue::Flag,
        help: "print the commented default config file",
        exits: true,
    },
    OptionSpec {
        long: "completions",
        short: None,
        value: OptionValue::Shell,
        help: "print a shell completion script",
        exits: true,
    },
    OptionSpec {
        long: "help",
        short: Some('h'),
        value: OptionValue::Flag,
        help: "show help",
        exits: true,
    },
    OptionSpec {
        long: "version",
        short: Some('V'),
        value: OptionValue::Flag,
        help: "show the version",
        exits: true,
    },
];

/// The text `farm --version` prints: the version, and the git commit
/// farm was built from when it was known at build time.
pub fn version_text() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match option_env!("FARM_GIT_COMMIT") {
        Some(commit) => format!("farm {version} ({commit})"),
        None => format!("farm {version}"),
    }
}

/// Parses arguments (without the program name).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Action, String> {
    let mut cli = Cli::default();
    let mut positional = Vec::new();
    let mut args = args.into_iter();
    let mut options_done = false;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        if options_done || !text.starts_with('-') || text == "-" {
            positional.push(PathBuf::from(arg));
            continue;
        }
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) => (n.to_owned(), Some(OsString::from(v))),
            None => (text.clone(), None),
        };
        let mut value = |name: &str| {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match name.as_str() {
            "--" => options_done = true,
            "-h" | "--help" => return Ok(Action::Help),
            "-V" | "--version" => return Ok(Action::Version),
            "--check-config" => return Ok(Action::CheckConfig),
            "--print-default-config" => return Ok(Action::PrintDefaultConfig),
            "--completions" => {
                let name = value("--completions")?.to_string_lossy().into_owned();
                return Shell::from_name(&name)
                    .map(Action::Completions)
                    .ok_or_else(|| format!("unknown shell \"{name}\"; one of: bash, zsh, fish"));
            }
            "--theme" => cli.theme = Some(value("--theme")?.to_string_lossy().into_owned()),
            "--cwd-file" => cli.cwd_file = Some(PathBuf::from(value("--cwd-file")?)),
            _ => return Err(format!("unknown option {text}")),
        }
    }
    if positional.len() > 2 {
        return Err("at most two directories can be given".into());
    }
    let mut positional = positional.into_iter();
    cli.left = positional.next();
    cli.right = positional.next();
    Ok(Action::Run(cli))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_dirs_and_options() {
        let Ok(Action::Run(cli)) = parse(args(&["/a", "--theme", "dos", "--cwd-file=/t", "/b"]))
        else {
            panic!("expected run");
        };
        assert_eq!(cli.left, Some(PathBuf::from("/a")));
        assert_eq!(cli.right, Some(PathBuf::from("/b")));
        assert_eq!(cli.theme.as_deref(), Some("dos"));
        assert_eq!(cli.cwd_file, Some(PathBuf::from("/t")));
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(parse(args(&["--bogus"])).is_err());
        assert!(parse(args(&["--theme"])).is_err());
        assert!(parse(args(&["a", "b", "c"])).is_err());
        assert_eq!(parse(args(&["-h"])), Ok(Action::Help));
        assert_eq!(parse(args(&["--check-config"])), Ok(Action::CheckConfig));
        assert_eq!(
            parse(args(&["--print-default-config"])),
            Ok(Action::PrintDefaultConfig)
        );
        assert_eq!(
            parse(args(&["--completions", "fish"])),
            Ok(Action::Completions(Shell::Fish))
        );
        assert_eq!(
            parse(args(&["--completions=zsh"])),
            Ok(Action::Completions(Shell::Zsh))
        );
        assert!(parse(args(&["--completions", "tcsh"])).is_err());
        assert!(parse(args(&["--completions"])).is_err());
        let Ok(Action::Run(cli)) = parse(args(&["--", "-dir"])) else {
            panic!("expected run");
        };
        assert_eq!(cli.left, Some(PathBuf::from("-dir")));
    }

    #[test]
    fn every_option_in_the_table_parses_and_is_in_the_usage() {
        for o in OPTIONS {
            let long = format!("--{}", o.long);
            assert!(USAGE.contains(&long), "{long} missing from USAGE");
            let mut list = vec![long];
            match o.value {
                OptionValue::Flag => {}
                OptionValue::Theme => list.push("dos".into()),
                OptionValue::File => list.push("/tmp/x".into()),
                OptionValue::Shell => list.push("bash".into()),
            }
            let refs: Vec<&str> = list.iter().map(String::as_str).collect();
            assert!(parse(args(&refs)).is_ok(), "{refs:?}");
            if let Some(c) = o.short {
                assert!(parse(args(&[&format!("-{c}")])).is_ok());
            }
        }
    }

    #[test]
    fn version_names_the_package_version() {
        assert!(version_text().starts_with(&format!("farm {}", env!("CARGO_PKG_VERSION"))));
    }
}
