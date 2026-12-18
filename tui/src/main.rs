//! The `farm` binary: argument handling and startup checks, then the UI.

use farm_core::config::{self, Platform};
use farm_tui::app::{App, AppConfig};
use farm_tui::cli::{self, Action, USAGE};
use farm_tui::runtime;
use farm_tui::settings::{LoadedConfig, default_config_text};
use farm_tui::theme::{ColorMode, THEME_NAMES, Theme};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Why farm stopped early.
enum Failure {
    /// Bad arguments or environment: exit status 2.
    Startup(String),
    /// The terminal failed while running: exit status 1.
    Runtime(String),
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(Failure::Startup(msg)) => {
            eprintln!("farm: {msg}");
            ExitCode::from(2)
        }
        Err(Failure::Runtime(msg)) => {
            eprintln!("farm: {msg}");
            ExitCode::from(1)
        }
    }
}

fn check_dir(dir: &Path) -> Result<(), Failure> {
    std::fs::read_dir(dir)
        .map(drop)
        .map_err(|e| Failure::Startup(format!("cannot open directory {}: {e}", dir.display())))
}

/// The theme: `--theme`, else `$FARM_THEME`, else the config's.
fn theme_index(arg: Option<&str>, configured: &str) -> Result<usize, Failure> {
    let unknown = |name: &str| {
        format!(
            "unknown theme \"{name}\"; available: {}",
            THEME_NAMES.join(", ")
        )
    };
    if let Some(name) = arg {
        return Theme::index_of(name).ok_or_else(|| Failure::Startup(unknown(name)));
    }
    let fallback = Theme::index_of(configured).unwrap_or(0);
    match std::env::var("FARM_THEME") {
        Ok(name) if !name.trim().is_empty() => Ok(Theme::index_of(&name).unwrap_or_else(|| {
            eprintln!("farm: FARM_THEME: {}", unknown(&name));
            fallback
        })),
        _ => Ok(fallback),
    }
}

/// `--check-config`: reports every diagnostic of the config file on
/// stderr; exit status 1 if there are errors or `$FARM_CONFIG` names a
/// missing file.
fn check_config() -> ExitCode {
    let env = |k: &str| std::env::var_os(k);
    let Some(location) = config::locate(Platform::current(), env, Path::is_file) else {
        println!("farm: no config location (set FARM_CONFIG or HOME); defaults apply");
        return ExitCode::SUCCESS;
    };
    let shown = location.path.display().to_string();
    if !location.exists {
        if std::env::var_os("FARM_CONFIG").is_some_and(|v| !v.is_empty()) {
            eprintln!("{shown}: no such file (named by FARM_CONFIG)");
            return ExitCode::from(1);
        }
        println!("{shown}: no config file; defaults apply");
        return ExitCode::SUCCESS;
    }
    let loaded = LoadedConfig::from_file(location.path);
    for d in &loaded.diagnostics {
        eprintln!("{shown}: {d}");
    }
    if loaded.has_errors() {
        ExitCode::from(1)
    } else {
        println!("{shown}: OK");
        ExitCode::SUCCESS
    }
}

fn write_cwd_file(file: &Path, cwd: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        cwd.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = cwd.to_string_lossy().into_owned().into_bytes();
    std::fs::write(file, bytes)
}

fn run() -> Result<ExitCode, Failure> {
    let action = cli::parse(std::env::args_os().skip(1))
        .map_err(|e| Failure::Startup(format!("{e}\n{USAGE}")))?;
    let cli = match action {
        Action::Help => {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        Action::Version => {
            println!("{}", cli::version_text());
            return Ok(ExitCode::SUCCESS);
        }
        Action::Completions(shell) => {
            print!("{}", farm_tui::completions::script(shell));
            return Ok(ExitCode::SUCCESS);
        }
        Action::PrintDefaultConfig => {
            print!("{}", default_config_text());
            return Ok(ExitCode::SUCCESS);
        }
        Action::CheckConfig => return Ok(check_config()),
        Action::Run(cli) => cli,
    };
    let left = cli.left.unwrap_or_else(|| PathBuf::from("."));
    let right = cli.right.unwrap_or_else(|| left.clone());
    check_dir(&left)?;
    check_dir(&right)?;
    let settings = LoadedConfig::discover(|k| std::env::var_os(k));
    let theme = theme_index(cli.theme.as_deref(), &settings.config.ui.theme)?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Failure::Startup(
            "standard input and output must be a terminal".into(),
        ));
    }
    let config = AppConfig {
        left,
        right,
        theme,
        color: ColorMode::detect(|k| std::env::var(k).ok()),
        home: std::env::home_dir(),
        size: crossterm::terminal::size().unwrap_or((80, 24)),
    };
    let mut app =
        App::new(config).map_err(|e| Failure::Startup(format!("cannot open panels: {e}")))?;
    app.apply_config(settings);
    if let Some(dir) = farm_core::state::data_dir() {
        app = app.with_data_dir(dir);
    }
    if std::env::var_os("FARM_NO_ZOXIDE").is_none_or(|v| v.is_empty()) {
        app.enable_zoxide();
    }
    let cwd = runtime::run(app).map_err(|e| Failure::Runtime(format!("terminal error: {e}")))?;
    if let Some(file) = cli.cwd_file {
        write_cwd_file(&file, &cwd)
            .map_err(|e| Failure::Runtime(format!("cannot write {}: {e}", file.display())))?;
    }
    Ok(ExitCode::SUCCESS)
}
