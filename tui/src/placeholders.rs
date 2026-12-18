//! Placeholders in user-menu and association commands.
//!
//! `{file}`, `{files}`, `{name}`, `{stem}`, `{ext}`, `{dir}` and `{other}`
//! are replaced by shell-quoted values (`{name}` and `{stem}` get a
//! leading `./` where they would start with `-`); any other text, braces included,
//! is kept as written (so `awk '{print $1}'` and `find -exec {} \;` work).

use crate::shell::quote;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placeholder {
    File,
    Files,
    Name,
    Stem,
    Ext,
    Dir,
    Other,
}

const PLACEHOLDERS: [(&str, Placeholder); 7] = [
    ("{file}", Placeholder::File),
    ("{files}", Placeholder::Files),
    ("{name}", Placeholder::Name),
    ("{stem}", Placeholder::Stem),
    ("{ext}", Placeholder::Ext),
    ("{dir}", Placeholder::Dir),
    ("{other}", Placeholder::Other),
];

/// What the placeholders refer to.
#[derive(Debug, Clone, Copy)]
pub struct CommandContext<'a> {
    /// The entry under the cursor; `None` on `..` or in an empty panel.
    pub cursor: Option<&'a Path>,
    /// The selected entries, or the cursor entry when nothing is selected.
    pub targets: &'a [PathBuf],
    /// The active panel's directory.
    pub dir: &'a Path,
    /// The other panel's directory.
    pub other: &'a Path,
}

/// Why a command could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandError {
    /// The command refers to the cursor file or the targets, and there is
    /// none.
    NoFile,
    /// A path is not valid Unicode, so it cannot be put into a shell
    /// command line without changing it.
    NotUnicode(PathBuf),
}

impl fmt::Display for ExpandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExpandError::NoFile => f.write_str("the command needs a file, and none is selected"),
            ExpandError::NotUnicode(path) => write!(
                f,
                "{} is not valid Unicode and cannot be passed to a command",
                path.display()
            ),
        }
    }
}

impl std::error::Error for ExpandError {}

/// Whether `template` contains any placeholder.
pub fn has_placeholder(template: &str) -> bool {
    PLACEHOLDERS.iter().any(|(p, _)| template.contains(p))
}

/// Replaces every placeholder in `template` with its quoted value.
pub fn expand(template: &str, ctx: &CommandContext<'_>) -> Result<String, ExpandError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match PLACEHOLDERS.iter().find(|(p, _)| tail.starts_with(p)) {
            Some((text, which)) => {
                out.push_str(&value(*which, ctx)?);
                rest = &tail[text.len()..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// [`expand`] for an association command: one without placeholders gets
/// the quoted cursor file appended.
pub fn expand_association(template: &str, ctx: &CommandContext<'_>) -> Result<String, ExpandError> {
    if has_placeholder(template) {
        expand(template, ctx)
    } else {
        Ok(format!("{template} {}", value(Placeholder::File, ctx)?))
    }
}

fn utf8(path: &Path) -> Result<&str, ExpandError> {
    path.to_str()
        .ok_or_else(|| ExpandError::NotUnicode(path.to_path_buf()))
}

fn part(path: &Path, piece: Option<&std::ffi::OsStr>) -> Result<String, ExpandError> {
    match piece {
        Some(p) => p
            .to_str()
            .map(quote)
            .ok_or_else(|| ExpandError::NotUnicode(path.to_path_buf())),
        None => Ok(quote("")),
    }
}

/// [`part`] for a name relative to the panel's directory, with `./` put
/// in front of a name that starts with `-`, so a command cannot take it
/// for an option.
fn relative(path: &Path, piece: Option<&std::ffi::OsStr>) -> Result<String, ExpandError> {
    match piece.and_then(|p| p.to_str()) {
        Some(p) if p.starts_with('-') => Ok(quote(&format!("./{p}"))),
        _ => part(path, piece),
    }
}

fn value(which: Placeholder, ctx: &CommandContext<'_>) -> Result<String, ExpandError> {
    let cursor = || ctx.cursor.ok_or(ExpandError::NoFile);
    match which {
        Placeholder::File => Ok(quote(utf8(cursor()?)?)),
        Placeholder::Files => {
            if ctx.targets.is_empty() {
                return Err(ExpandError::NoFile);
            }
            let quoted = ctx
                .targets
                .iter()
                .map(|p| utf8(p).map(quote))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(quoted.join(" "))
        }
        Placeholder::Name => {
            let path = cursor()?;
            relative(path, Some(path.file_name().unwrap_or(path.as_os_str())))
        }
        Placeholder::Stem => {
            let path = cursor()?;
            relative(path, path.file_stem())
        }
        Placeholder::Ext => {
            let path = cursor()?;
            part(path, path.extension())
        }
        Placeholder::Dir => Ok(quote(utf8(ctx.dir)?)),
        Placeholder::Other => Ok(quote(utf8(ctx.other)?)),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    fn ctx<'a>(cursor: Option<&'a Path>, targets: &'a [PathBuf]) -> CommandContext<'a> {
        CommandContext {
            cursor,
            targets,
            dir: Path::new("/work dir"),
            other: Path::new("/other"),
        }
    }

    #[test]
    fn every_placeholder_is_quoted() {
        let file = Path::new("/work dir/my file.tar.gz");
        let targets = [file.to_path_buf(), PathBuf::from("/work dir/it's")];
        let c = ctx(Some(file), &targets);
        assert_eq!(
            expand("x {file} {name} {stem} {ext} {dir} {other}", &c).unwrap(),
            "x '/work dir/my file.tar.gz' 'my file.tar.gz' 'my file.tar' gz '/work dir' /other"
        );
        assert_eq!(
            expand("du -sh {files}", &c).unwrap(),
            "du -sh '/work dir/my file.tar.gz' '/work dir/it'\\''s'"
        );
    }

    #[test]
    fn other_braces_stay_literal() {
        let file = Path::new("/a/b.txt");
        let c = ctx(Some(file), &[]);
        assert_eq!(
            expand("awk '{print $1}' {file} {} {{name}} {fil", &c).unwrap(),
            "awk '{print $1}' /a/b.txt {} {b.txt} {fil"
        );
        assert_eq!(expand("{stem}.pdf", &c).unwrap(), "b.pdf");
        assert_eq!(
            expand("ext={ext}", &ctx(Some(Path::new("/a/README")), &[])).unwrap(),
            "ext=''"
        );
    }

    #[test]
    fn hostile_names_cannot_escape_quoting() {
        let file = Path::new("/d/$(rm -rf ~); `x` \"q\" 'a'\n");
        let c = ctx(Some(file), &[]);
        assert_eq!(
            expand("cat {name}", &c).unwrap(),
            "cat '$(rm -rf ~); `x` \"q\" '\\''a'\\''\n'"
        );
    }

    #[test]
    fn missing_files_and_non_utf8_are_errors() {
        let c = ctx(None, &[]);
        assert_eq!(expand("echo {file}", &c), Err(ExpandError::NoFile));
        assert_eq!(expand("echo {files}", &c), Err(ExpandError::NoFile));
        assert_eq!(expand("ls {dir}", &c).unwrap(), "ls '/work dir'");

        let raw = Path::new(OsStr::from_bytes(b"/d/caf\xe9.txt"));
        let c = ctx(Some(raw), &[]);
        assert_eq!(
            expand("cat {file}", &c),
            Err(ExpandError::NotUnicode(raw.to_path_buf()))
        );
        assert!(expand("cat {stem}", &c).is_err());
        assert_eq!(expand("echo plain", &c).unwrap(), "echo plain");
    }

    #[test]
    fn associations_append_the_file_without_placeholders() {
        let file = Path::new("/a/b c.mp4");
        let c = ctx(Some(file), &[]);
        assert_eq!(expand_association("mpv", &c).unwrap(), "mpv '/a/b c.mp4'");
        assert_eq!(
            expand_association("glow -p {name}", &c).unwrap(),
            "glow -p 'b c.mp4'"
        );
    }
}
