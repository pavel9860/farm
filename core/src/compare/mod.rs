//! Folder comparison: which names differ between two directories, and
//! which side has the newer copy. [`sync`] turns a comparison into copy
//! and trash jobs.
//!
//! Comparison reads directory listings and, in content mode, whole files,
//! so it belongs on a worker thread; it checks a cancel flag between
//! entries and between 1 MiB chunks.

pub mod sync;

use crate::platform::{NAMES_FOLD_CASE, fold_name};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// Modification times closer than this count as equal (FAT stores them
/// with 2-second resolution).
pub const TIME_TOLERANCE: Duration = Duration::from_secs(2);

const CHUNK: usize = 1 << 20;

/// What decides whether two files are the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompareMode {
    /// Size and modification time.
    #[default]
    SizeTime,
    /// Size only; times are ignored (for copies that did not keep them).
    Size,
    /// Size, then every byte.
    Content,
}

/// How to compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompareOptions {
    /// What makes two files equal.
    pub mode: CompareMode,
    /// Descend into directories present on both sides.
    pub recursive: bool,
}

/// How a name compares between the two sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Only on the left.
    LeftOnly,
    /// Only on the right.
    RightOnly,
    /// Differs; the left copy was modified later.
    LeftNewer,
    /// Differs; the right copy was modified later.
    RightNewer,
    /// Differs, and neither side is known to be newer.
    Different,
    /// Equal under the chosen mode (directories on both sides are equal).
    Same,
}

/// One compared name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareEntry {
    /// Path relative to the compared directories.
    pub rel: PathBuf,
    /// The outcome.
    pub status: Status,
    /// The entry is a directory on the side(s) where it exists.
    pub is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

fn kind(meta: &Metadata) -> Kind {
    let t = meta.file_type();
    if t.is_symlink() {
        Kind::Symlink
    } else if t.is_dir() {
        Kind::Dir
    } else if t.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "comparison cancelled")
}

/// Compares the directories `left` and `right`, never following symbolic
/// links. Results are sorted by relative path; with `recursive`, the
/// contents of directories present on both sides follow the directory's
/// own entry, while a directory on one side only is reported once.
/// Where file names ignore case ([`NAMES_FOLD_CASE`]), names that differ
/// only in case are the same entry, reported under the left side's name.
/// Fails with [`io::ErrorKind::Interrupted`] once `cancel` is set.
pub fn compare(
    left: &Path,
    right: &Path,
    options: CompareOptions,
    cancel: &AtomicBool,
) -> io::Result<Vec<CompareEntry>> {
    compare_folding(left, right, options, NAMES_FOLD_CASE, cancel)
}

fn compare_folding(
    left: &Path,
    right: &Path,
    options: CompareOptions,
    fold: bool,
    cancel: &AtomicBool,
) -> io::Result<Vec<CompareEntry>> {
    let mut out = Vec::new();
    let sides = Sides { left, right, fold };
    sides.compare_dir(Path::new(""), options, cancel, &mut out)?;
    Ok(out)
}

fn names(dir: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name()))
        .collect()
}

/// `names` keyed by their matching key.
fn keyed(names: &[OsString], fold: bool) -> BTreeMap<OsString, OsString> {
    names
        .iter()
        .map(|n| (fold_name(n, fold), n.clone()))
        .collect()
}

/// Both sides' names keyed for matching: folded when `fold` is set and
/// neither side holds two names that fold together (a case-sensitive
/// volume), exact otherwise.
fn keyed_sides(
    left: Vec<OsString>,
    right: Vec<OsString>,
    fold: bool,
) -> [BTreeMap<OsString, OsString>; 2] {
    if fold {
        let (l, r) = (keyed(&left, true), keyed(&right, true));
        if l.len() == left.len() && r.len() == right.len() {
            return [l, r];
        }
    }
    [keyed(&left, false), keyed(&right, false)]
}

/// The two compared roots and how names are matched between them.
struct Sides<'a> {
    left: &'a Path,
    right: &'a Path,
    fold: bool,
}

impl Sides<'_> {
    fn compare_dir(
        &self,
        rel: &Path,
        options: CompareOptions,
        cancel: &AtomicBool,
        out: &mut Vec<CompareEntry>,
    ) -> io::Result<()> {
        let (l, r) = (self.left.join(rel), self.right.join(rel));
        let [left_names, right_names] = keyed_sides(names(&l)?, names(&r)?, self.fold);
        let mut keys: Vec<&OsString> = left_names.keys().chain(right_names.keys()).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let (ln, rn) = (left_names.get(key), right_names.get(key));
            let Some(name) = ln.or(rn) else {
                continue;
            };
            let child = rel.join(name);
            let lm = ln.map(|n| fs::symlink_metadata(l.join(n))).transpose()?;
            let rm = rn.map(|n| fs::symlink_metadata(r.join(n))).transpose()?;
            let (lp, rp) = (l.join(ln.unwrap_or(name)), r.join(rn.unwrap_or(name)));
            let (status, is_dir) = match (&lm, &rm) {
                (Some(m), None) => (Status::LeftOnly, kind(m) == Kind::Dir),
                (None, Some(m)) => (Status::RightOnly, kind(m) == Kind::Dir),
                (Some(lm), Some(rm)) => {
                    let both_dirs = kind(lm) == Kind::Dir && kind(rm) == Kind::Dir;
                    let status = if both_dirs {
                        Status::Same
                    } else {
                        compare_entries(&lp, lm, &rp, rm, options.mode, cancel)?
                    };
                    (status, both_dirs)
                }
                (None, None) => continue,
            };
            out.push(CompareEntry {
                rel: child.clone(),
                status,
                is_dir,
            });
            if is_dir && status == Status::Same && options.recursive {
                if rn.is_some_and(|n| Some(n) != ln) {
                    // Different case on the right: descend under its own name.
                    let sides = Sides {
                        left: &lp,
                        right: &rp,
                        fold: self.fold,
                    };
                    let at = out.len();
                    sides.compare_dir(Path::new(""), options, cancel, out)?;
                    for e in &mut out[at..] {
                        e.rel = child.join(&e.rel);
                    }
                } else {
                    self.compare_dir(&child, options, cancel, out)?;
                }
            }
        }
        Ok(())
    }
}

/// Which side is newer, if their times differ by more than
/// [`TIME_TOLERANCE`].
fn newer(left: Option<SystemTime>, right: Option<SystemTime>) -> Option<Status> {
    let (l, r) = (left?, right?);
    match l.duration_since(r) {
        Ok(d) if d > TIME_TOLERANCE => Some(Status::LeftNewer),
        Ok(_) => None,
        Err(e) if e.duration() > TIME_TOLERANCE => Some(Status::RightNewer),
        Err(_) => None,
    }
}

fn compare_entries(
    lp: &Path,
    lm: &Metadata,
    rp: &Path,
    rm: &Metadata,
    mode: CompareMode,
    cancel: &AtomicBool,
) -> io::Result<Status> {
    let (lk, rk) = (kind(lm), kind(rm));
    if lk != rk || lk == Kind::Dir {
        return Ok(Status::Different);
    }
    if lk == Kind::Symlink {
        let same = fs::read_link(lp)? == fs::read_link(rp)?;
        return Ok(if same {
            Status::Same
        } else {
            Status::Different
        });
    }
    let same_size = lm.len() == rm.len();
    let newer = newer(lm.modified().ok(), rm.modified().ok());
    let differs_by_time = || newer.unwrap_or(Status::Different);
    let mode = match mode {
        CompareMode::Content if lk != Kind::File => CompareMode::SizeTime,
        mode => mode,
    };
    Ok(match mode {
        CompareMode::Size if same_size => Status::Same,
        CompareMode::Size => Status::Different,
        CompareMode::SizeTime if same_size && newer.is_none() => Status::Same,
        CompareMode::SizeTime => differs_by_time(),
        CompareMode::Content if same_size && same_content(lp, rp, cancel)? => Status::Same,
        CompareMode::Content => differs_by_time(),
    })
}

/// Reads until `buf` is full or the file ends; returns the bytes read.
fn fill(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Whether both handles are the same file (hard links to one inode).
#[cfg(unix)]
fn same_file(a: &File, b: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.metadata(), b.metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_: &File, _: &File) -> bool {
    false
}

/// Whether two files have the same bytes, streamed in 1 MiB chunks.
pub fn same_content(a: &Path, b: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let (mut fa, mut fb) = (File::open(a)?, File::open(b)?);
    if same_file(&fa, &fb) {
        return Ok(true);
    }
    let (mut ba, mut bb) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let na = fill(&mut fa, &mut ba)?;
        let nb = fill(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na < CHUNK {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rels(entries: &[CompareEntry]) -> Vec<(String, Status)> {
        entries
            .iter()
            .map(|e| (e.rel.to_string_lossy().replace('\\', "/"), e.status))
            .collect()
    }

    #[test]
    fn folded_names_match_across_case() {
        let tmp = tempfile::tempdir().unwrap();
        let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
        fs::create_dir_all(l.join("Docs")).unwrap();
        fs::create_dir_all(r.join("docs")).unwrap();
        fs::write(l.join("ReadMe.txt"), "same").unwrap();
        fs::write(r.join("README.TXT"), "same").unwrap();
        fs::write(l.join("Docs/A.md"), "x").unwrap();
        fs::write(r.join("docs/a.md"), "y!").unwrap();
        fs::write(r.join("docs/only.md"), "z").unwrap();
        let options = CompareOptions {
            mode: CompareMode::Content,
            recursive: true,
        };
        let no = AtomicBool::new(false);
        let got = compare_folding(&l, &r, options, true, &no).unwrap();
        assert_eq!(
            rels(&got),
            [
                ("Docs".to_owned(), Status::Same),
                ("Docs/A.md".to_owned(), Status::Different),
                ("Docs/only.md".to_owned(), Status::RightOnly),
                ("ReadMe.txt".to_owned(), Status::Same),
            ]
        );
        let exact = compare_folding(&l, &r, options, false, &no).unwrap();
        assert!(exact.iter().all(|e| e.status != Status::Same), "{exact:?}");
    }

    #[test]
    fn names_that_collide_on_one_side_match_exactly() {
        let tmp = tempfile::tempdir().unwrap();
        let (l, r) = (tmp.path().join("l"), tmp.path().join("r"));
        fs::create_dir_all(&l).unwrap();
        fs::create_dir_all(&r).unwrap();
        fs::write(l.join("a"), "1").unwrap();
        fs::write(l.join("A"), "2").unwrap();
        fs::write(r.join("a"), "1").unwrap();
        let options = CompareOptions::default();
        let no = AtomicBool::new(false);
        let Ok(got) = compare_folding(&l, &r, options, true, &no) else {
            panic!("compare failed");
        };
        if fs::read_dir(&l).unwrap().count() == 2 {
            assert_eq!(
                rels(&got),
                [
                    ("A".to_owned(), Status::LeftOnly),
                    ("a".to_owned(), Status::Same)
                ]
            );
        }
    }
}
