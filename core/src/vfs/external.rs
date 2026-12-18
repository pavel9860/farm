//! 7z and rar archives, read through an external program found on PATH
//! at run time: 7-Zip (`7zz`, `7z`, `7za`) or bsdtar.
//!
//! The listing is parsed from the program's output into the same index
//! as the built-in formats, so the same name rules apply. Each entry is
//! streamed from the program's standard output; its exact declared size
//! is enforced, so a name the program matched more than once is an error,
//! never a silently wrong file.

use super::index::{DataRef, Index, IndexBuilder, RawEntry, not_found};
use super::limits::{Exact, Guard, Limits};
use super::{Backend, VPath, VfsEntry, VfsKind, encrypted_error};
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

/// Which program family an [`ExternalTool`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// 7-Zip's command line (`7zz`, `7z`, `7za`).
    SevenZip,
    /// libarchive's bsdtar.
    Bsdtar,
}

/// An archive program found on PATH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTool {
    /// Full path of the program.
    pub program: PathBuf,
    /// Its family.
    pub kind: ToolKind,
}

/// The first of `7zz`, `7z`, `7za`, `bsdtar` found on PATH.
pub fn find_tool() -> Option<ExternalTool> {
    let path = std::env::var_os("PATH")?;
    let candidates = [
        ("7zz", ToolKind::SevenZip),
        ("7z", ToolKind::SevenZip),
        ("7za", ToolKind::SevenZip),
        ("bsdtar", ToolKind::Bsdtar),
    ];
    for (name, kind) in candidates {
        for dir in std::env::split_paths(&path) {
            let program = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if program.is_file() {
                return Some(ExternalTool { program, kind });
            }
        }
    }
    None
}

/// A password that no archive has, so that 7-Zip fails on encrypted data
/// instead of asking for one.
const NO_PASSWORD: &str = "-pfarm-no-password";

/// Most bytes of the program's error output kept for a message.
const MAX_STDERR: u64 = 4096;

/// An archive read through an external program.
pub(crate) struct ExternalBackend {
    tool: ExternalTool,
    path: PathBuf,
    index: Index,
    limits: Limits,
}

fn run_listing(tool: &ExternalTool, path: &Path, cancel: &AtomicBool) -> io::Result<String> {
    let mut cmd = Command::new(&tool.program);
    match tool.kind {
        ToolKind::SevenZip => {
            cmd.args(["l", "-slt", NO_PASSWORD, "--"]).arg(path);
        }
        ToolKind::Bsdtar => {
            cmd.arg("-tvf").arg(path);
        }
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out = Vec::new();
    let mut stdout = child.stdout.take();
    let mut buf = [0u8; 65536];
    while let Some(s) = stdout.as_mut() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(super::cancelled_error());
        }
        match s.read(&mut buf)? {
            0 => break,
            n => out.extend_from_slice(&buf[..n]),
        }
    }
    let err = read_stderr(&mut child);
    let status = child.wait()?;
    if !status.success() {
        return Err(tool_error(tool, &err));
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn read_stderr(child: &mut Child) -> String {
    let mut text = String::new();
    if let Some(e) = child.stderr.take() {
        let _ = e.take(MAX_STDERR).read_to_string(&mut text);
    }
    text
}

fn tool_error(tool: &ExternalTool, stderr: &str) -> io::Error {
    let name = tool
        .program
        .file_name()
        .unwrap_or(OsStr::new("?"))
        .to_string_lossy();
    let detail = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    io::Error::other(format!("{name} failed: {detail}"))
}

/// Parses `7z l -slt` output into raw entries.
pub(crate) fn parse_7z(text: &str) -> Vec<RawEntry> {
    let mut out = Vec::new();
    let text = text.replace("\r\n", "\n");
    let Some((_, body)) = text.split_once("\n----------") else {
        return out;
    };
    for block in body.split("\n\n") {
        let mut path = None;
        let mut folder = false;
        let mut size = 0;
        let mut modified = None;
        let mut perms = None;
        let mut encrypted = false;
        let mut link = None;
        for line in block.lines() {
            let Some((key, value)) = line
                .split_once(" = ")
                .or_else(|| line.strip_suffix(" =").map(|k| (k, "")))
            else {
                continue;
            };
            match key.trim() {
                "Path" => path = Some(value.to_owned()),
                "Folder" => folder = value.trim() == "+",
                "Size" => size = value.trim().parse().unwrap_or(0),
                "Modified" => modified = parse_7z_time(value.trim()),
                "Attributes" => {
                    perms = value
                        .split_whitespace()
                        .find(|w| w.len() == 10 && w[1..].chars().all(|c| "rwxsStT-".contains(c)))
                        .map(str::to_owned);
                    if value.starts_with('D') {
                        folder = true;
                    }
                }
                "Encrypted" => encrypted = value.trim() == "+",
                "Symbolic Link" if !value.is_empty() => link = Some(value.to_owned()),
                _ => {}
            }
        }
        let Some(path) = path else { continue };
        let is_link = link.is_some() || perms.as_deref().is_some_and(|p| p.starts_with('l'));
        let kind = if folder {
            VfsKind::Dir
        } else if is_link {
            VfsKind::Symlink {
                target: link.unwrap_or_default(),
            }
        } else {
            VfsKind::File
        };
        let data = if kind == VfsKind::File {
            DataRef::Name(path.clone())
        } else {
            DataRef::None
        };
        // Windows builds of 7-Zip print backslash separators.
        let shown = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path
        };
        let mut raw = RawEntry::new(shown, kind, size, data);
        raw.modified = modified;
        raw.mode = perms.as_deref().map(mode_of);
        raw.encrypted = encrypted;
        out.push(raw);
    }
    out
}

/// `2024-01-02 03:04:05[.fraction]` as UTC.
fn parse_7z_time(text: &str) -> Option<std::time::SystemTime> {
    let (date, time) = text.split_once(' ')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
    let time = time.split('.').next()?;
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, s) = (t.next()??, t.next()??, t.next()??);
    let days = super::zip::days_from_civil(y, u32::try_from(m).ok()?, u32::try_from(dd).ok()?);
    let secs = u64::try_from(days * 86_400 + h * 3600 + mi * 60 + s).ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

/// Permission bits of an `ls`-style string like `-rwxr-x---`.
fn mode_of(perms: &str) -> u32 {
    let bits: Vec<char> = perms.chars().skip(1).collect();
    let mut mode = 0;
    for (i, c) in bits.iter().take(9).enumerate() {
        if *c != '-' && !matches!(c, 'S' | 'T') {
            mode |= 1 << (8 - i);
        }
    }
    mode
}

/// Parses `bsdtar -tv` output (`ls -l` style lines) into raw entries.
pub(crate) fn parse_bsdtar(text: &str) -> Vec<RawEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        let mut fields = Vec::new();
        for _ in 0..8 {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            fields.push(&rest[..end]);
            rest = &rest[end..];
        }
        let name = rest.strip_prefix(' ').unwrap_or(rest);
        if fields.len() < 8 || name.is_empty() || fields[0].len() != 10 {
            continue;
        }
        let perms = fields[0];
        let size = fields[4].parse().unwrap_or(0);
        let (name, kind) = match perms.chars().next() {
            Some('d') => (name.to_owned(), VfsKind::Dir),
            Some('l') => match name.split_once(" -> ") {
                Some((n, t)) => (
                    n.to_owned(),
                    VfsKind::Symlink {
                        target: t.to_owned(),
                    },
                ),
                None => (name.to_owned(), VfsKind::Other),
            },
            Some('-') => match name.split_once(" link to ") {
                Some((n, _)) => (n.to_owned(), VfsKind::Other),
                None => (name.to_owned(), VfsKind::File),
            },
            _ => (name.to_owned(), VfsKind::Other),
        };
        let data = if kind == VfsKind::File {
            DataRef::Name(name.clone())
        } else {
            DataRef::None
        };
        let mut raw = RawEntry::new(name, kind, size, data);
        raw.mode = Some(mode_of(perms));
        out.push(raw);
    }
    out
}

impl ExternalBackend {
    pub fn open(
        tool: ExternalTool,
        path: &Path,
        limits: Limits,
        cancel: &AtomicBool,
    ) -> io::Result<ExternalBackend> {
        let text = run_listing(&tool, path, cancel)?;
        let raws = match tool.kind {
            ToolKind::SevenZip => parse_7z(&text),
            ToolKind::Bsdtar => parse_bsdtar(&text),
        };
        let mut builder = IndexBuilder::new(limits.max_entries);
        for raw in raws {
            builder.add(raw)?;
        }
        Ok(ExternalBackend {
            tool,
            path: path.to_path_buf(),
            index: builder.finish(),
            limits,
        })
    }
}

/// The program's standard output; on end of data the exit status is
/// checked, and dropping it early kills the program.
struct ChildReader {
    child: Child,
    stdout: ChildStdout,
    tool: ExternalTool,
    done: bool,
}

impl Read for ChildReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        let n = self.stdout.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.done = true;
            let err = read_stderr(&mut self.child);
            if !self.child.wait()?.success() {
                return Err(tool_error(&self.tool, &err));
            }
        }
        Ok(n)
    }
}

impl Drop for ChildReader {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Backend for ExternalBackend {
    fn format_name(&self) -> String {
        let name = self
            .tool
            .program
            .file_name()
            .unwrap_or(OsStr::new("?"))
            .to_string_lossy()
            .into_owned();
        let ext = self
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        format!("{ext} (via {name})")
    }

    fn read_dir(&self, path: &VPath) -> io::Result<Vec<VfsEntry>> {
        self.index.read_dir(path)
    }

    fn stat(&self, path: &VPath) -> io::Result<VfsEntry> {
        self.index.stat(path)
    }

    fn walk(&self, path: &VPath) -> io::Result<Vec<(VPath, VfsEntry)>> {
        self.index.walk(path)
    }

    fn open(&self, path: &VPath) -> io::Result<Box<dyn Read + Send>> {
        let node = self.index.node(path)?;
        if node.entry.kind != VfsKind::File {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{path} is not a file"),
            ));
        }
        if node.entry.encrypted {
            return Err(encrypted_error(path));
        }
        let DataRef::Name(name) = &node.data else {
            return Err(not_found(path));
        };
        if name.contains(['*', '?'])
            || (self.tool.kind == ToolKind::Bsdtar && name.contains(['[', '\\']))
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "{path}: names with wildcard characters cannot be read through the external program"
                ),
            ));
        }
        let mut cmd = Command::new(&self.tool.program);
        match self.tool.kind {
            ToolKind::SevenZip => {
                cmd.args(["x", "-so", "-spd", NO_PASSWORD, "--"])
                    .arg(&self.path)
                    .arg(name);
            }
            ToolKind::Bsdtar => {
                cmd.arg("-xOf").arg(&self.path).arg("--").arg(name);
            }
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return Err(io::Error::other("cannot read the program's output"));
        };
        let reader = ChildReader {
            child,
            stdout,
            tool: self.tool.clone(),
            done: false,
        };
        let size = node.entry.size;
        Ok(Box::new(Guard::new(
            Exact::new(reader, size, None),
            None,
            self.limits,
        )))
    }

    fn hidden(&self) -> Vec<(String, String)> {
        self.index.hidden().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLT: &str = "\
7-Zip [64] 16.02 : Copyright (c) 1999-2016 Igor Pavlov : 2016-05-21

Listing archive: t.7z

--
Path = t.7z
Type = 7z
Physical Size = 300

----------
Path = dir
Size = 0
Packed Size = 0
Modified = 2024-01-02 03:04:05
Attributes = D_ drwxr-xr-x
CRC =
Encrypted = -
Method =
Block =

Path = dir/a.txt
Size = 5
Packed Size = 9
Modified = 2024-01-02 03:04:05.1234567
Attributes = A_ -rw-r--r--
CRC = 3610A686
Encrypted = -
Method = LZMA2:12
Block = 0

Path = ../evil
Size = 3
Attributes = A_ -rw-r--r--

Path = secret.bin
Size = 7
Attributes = A_ -rw-------
Encrypted = +

Path = link
Size = 5
Attributes = A_ lrwxrwxrwx
";

    #[test]
    fn parses_7z_technical_listing() {
        let raws = parse_7z(SLT);
        let names: Vec<&str> = raws.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["dir", "dir/a.txt", "../evil", "secret.bin", "link"]);
        assert_eq!(raws[0].kind, VfsKind::Dir);
        assert_eq!(raws[1].kind, VfsKind::File);
        assert_eq!(raws[1].size, 5);
        assert_eq!(raws[1].mode, Some(0o644));
        assert!(raws[1].modified.is_some());
        assert!(raws[3].encrypted);
        assert!(matches!(raws[4].kind, VfsKind::Symlink { .. }));
        let mut b = IndexBuilder::new(100);
        for r in raws {
            b.add(r).unwrap();
        }
        let index = b.finish();
        assert_eq!(index.hidden().len(), 1);
    }

    #[test]
    fn parses_bsdtar_listing() {
        let text = "\
drwxr-xr-x  0 user   staff       0 Jan  2 03:04 dir/
-rw-r--r--  0 user   staff       5 Jan  2 03:04 dir/a b.txt
lrwxr-xr-x  0 user   staff       0 Jan  2  2020 dir/l -> a b.txt
hrw-r--r--  0 user   staff       0 Jan  2  2020 dir/h link to dir/a b.txt
";
        let raws = parse_bsdtar(text);
        assert_eq!(raws.len(), 4);
        assert_eq!(raws[1].name, "dir/a b.txt");
        assert_eq!(raws[1].size, 5);
        assert_eq!(raws[1].kind, VfsKind::File);
        assert_eq!(
            raws[2].kind,
            VfsKind::Symlink {
                target: "a b.txt".into()
            }
        );
        assert_eq!(raws[3].kind, VfsKind::Other);
    }

    #[test]
    fn modes_from_ls_strings() {
        assert_eq!(mode_of("-rwxr-x---"), 0o750);
        assert_eq!(mode_of("drwxr-xr-x"), 0o755);
    }
}
