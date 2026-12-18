//! Browsing archives through the VFS: every built-in format, nested
//! archives, single compressed files, and hostile archives (unsafe names,
//! links out of the archive, bombs, encrypted and broken data).

mod vfs_common;

use farm_core::vfs::{
    ArchiveFormat, Compression, Limits, Location, VPath, Vfs, VfsKind, detect, is_limit_error,
};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};
use vfs_common::*;

fn root(path: &Path) -> Location {
    Location::archive_root(Location::Local(path.to_path_buf()))
}

fn at(path: &Path, inner: &str) -> Location {
    Location::Archive {
        archive: Box::new(Location::Local(path.to_path_buf())),
        inner: VPath::parse(inner).unwrap(),
    }
}

fn names(vfs: &Vfs, loc: &Location) -> Vec<String> {
    let mut n: Vec<String> = vfs
        .read_dir(loc)
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    n.sort();
    n
}

fn read_all(vfs: &Vfs, loc: &Location) -> String {
    let mut s = String::new();
    vfs.open(loc).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn no() -> AtomicBool {
    AtomicBool::new(false)
}

fn check_sample(vfs: &Vfs, path: &Path) {
    assert_eq!(names(vfs, &root(path)), ["docs", "top.txt"]);
    assert_eq!(
        names(vfs, &at(path, "docs")),
        ["deep", "link", "readme.txt"]
    );
    assert_eq!(read_all(vfs, &at(path, "docs/readme.txt")), "hello archive");
    assert_eq!(read_all(vfs, &at(path, "docs/deep/inner.txt")), "deep data");
    let e = vfs.stat(&at(path, "top.txt")).unwrap();
    assert_eq!(e.kind, VfsKind::File);
    assert_eq!(e.size, 9);
    assert_eq!(e.mode, Some(0o640));
    assert_eq!(e.modified, Some(UNIX_EPOCH + Duration::from_secs(MTIME)));
    let link = vfs.stat(&at(path, "docs/link")).unwrap();
    assert_eq!(
        link.kind,
        VfsKind::Symlink {
            target: "readme.txt".into()
        }
    );
    assert!(vfs.stat(&at(path, "docs/deep")).unwrap().is_dir());
}

#[test]
fn every_tar_flavour_lists_and_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    for (c, name) in TARS {
        let path = write(tmp.path(), name, &compress(&tar(&sample()), *c));
        assert_eq!(
            detect(&path).unwrap(),
            Some(ArchiveFormat::Tar(*c)),
            "{name}"
        );
        check_sample(&vfs, &path);
        let backend = vfs.backend(&Location::Local(path.clone()), &no()).unwrap();
        assert_eq!(backend.format_name(), format!("tar{}", c.suffix()));
        assert!(backend.is_read_only());
    }
}

#[test]
#[cfg_attr(windows, ignore = "Unix mode bits in zip metadata")]
fn zip_lists_and_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let path = write(tmp.path(), "t.zip", &zip(&sample()));
    assert_eq!(detect(&path).unwrap(), Some(ArchiveFormat::Zip));
    check_sample(&Vfs::default(), &path);
}

#[test]
fn read_many_visits_each_file_once_in_one_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    for (c, name) in TARS {
        let path = write(tmp.path(), name, &compress(&tar(&sample()), *c));
        let backend = vfs.backend(&Location::Local(path), &no()).unwrap();
        let wanted: Vec<VPath> = ["top.txt", "docs/readme.txt", "docs/missing"]
            .iter()
            .map(|p| VPath::parse(p).unwrap())
            .collect();
        let mut seen = Vec::new();
        backend
            .read_many(&wanted, &mut |p, data| {
                let text = data.map(|r| {
                    let mut s = String::new();
                    r.read_to_string(&mut s).unwrap();
                    s
                });
                seen.push((p.as_str().to_owned(), text.ok()));
                true
            })
            .unwrap();
        seen.sort();
        assert_eq!(
            seen,
            [
                ("docs/missing".to_owned(), None),
                (
                    "docs/readme.txt".to_owned(),
                    Some("hello archive".to_owned())
                ),
                ("top.txt".to_owned(), Some("top level".to_owned())),
            ],
            "{name}"
        );
    }
}

#[test]
fn single_compressed_files_show_as_one_file() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    for (c, name) in [
        (Compression::Gzip, "notes.txt.gz"),
        (Compression::Bzip2, "notes.txt.bz2"),
        (Compression::Xz, "notes.txt.xz"),
        (Compression::Zstd, "notes.txt.zst"),
    ] {
        let path = write(tmp.path(), name, &compress(b"plain notes", c));
        assert_eq!(detect(&path).unwrap(), Some(ArchiveFormat::Compressed(c)));
        assert_eq!(names(&vfs, &root(&path)), ["notes.txt"], "{name}");
        assert_eq!(vfs.stat(&at(&path, "notes.txt")).unwrap().size, 11);
        assert_eq!(read_all(&vfs, &at(&path, "notes.txt")), "plain notes");
    }
}

#[test]
fn multi_frame_zstd_and_multi_member_gzip_read_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    for c in [Compression::Zstd, Compression::Gzip] {
        let mut data = compress(b"first ", c);
        data.extend(compress(b"second", c));
        let name = format!("two{}", c.suffix());
        let path = write(tmp.path(), &name, &data);
        assert_eq!(read_all(&vfs, &at(&path, "two")), "first second");
    }
}

#[test]
fn nested_archives_open_from_inside_and_temp_copies_are_cleaned() {
    let tmp = tempfile::tempdir().unwrap();
    let inner_zip = zip(&sample());
    let outer = tar(&[Dir("pack"), File("pack/inner.zip", inner_zip)]);
    let path = write(
        tmp.path(),
        "outer.tar.gz",
        &compress(&outer, Compression::Gzip),
    );
    let vfs = Vfs::default();
    let inner_file = at(&path, "pack/inner.zip");
    let nested_root = Location::archive_root(inner_file.clone());
    assert_eq!(names(&vfs, &nested_root), ["docs", "top.txt"]);
    let deep = nested_root
        .join("docs")
        .unwrap()
        .join("readme.txt")
        .unwrap();
    assert_eq!(read_all(&vfs, &deep), "hello archive");
    assert_eq!(
        deep.to_string(),
        format!("{}:/pack/inner.zip:/docs/readme.txt", path.display())
    );
    assert_eq!(
        deep.display_path(),
        path.join("pack/inner.zip/docs/readme.txt")
    );
    let copy = vfs.materialize(&deep, &no()).unwrap();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "hello archive");
    assert_eq!(copy.file_name().unwrap(), "readme.txt");
    let temp = vfs.temp_dir().unwrap();
    assert!(copy.starts_with(&temp));
    drop(vfs);
    assert!(
        !temp.exists(),
        "the temporary folder is removed with the Vfs"
    );
}

#[test]
fn hostile_names_are_hidden_from_tar_and_zip() {
    let tmp = tempfile::tempdir().unwrap();
    let members = vec![
        file("../escape.txt", "x"),
        file("/etc/abs.txt", "x"),
        file("a/../../up.txt", "x"),
        file("ok.txt", "first"),
        file("ok.txt", "second"),
        file("C:win.txt", "x"),
        Link("ln", "/etc"),
        file("ln/passwd", "x"),
        file("./dot/./x.txt", "x"),
    ];
    let vfs = Vfs::default();
    let t = write(tmp.path(), "h.tar", &tar(&members));
    assert_eq!(names(&vfs, &root(&t)), ["dot", "ln", "ok.txt"]);
    assert_eq!(read_all(&vfs, &at(&t, "ok.txt")), "first");
    let backend = vfs.backend(&Location::Local(t), &no()).unwrap();
    assert_eq!(backend.hidden().len(), 6, "{:?}", backend.hidden());

    let raw: Vec<(&[u8], &[u8], u16)> = vec![
        (b"../../etc/passwd", b"root", 0),
        (b"/etc/shadow", b"x", 0),
        (b"dir\\..\\..\\win.txt", b"x", 0),
        (b"nul\0byte", b"x", 0),
        (b"good.txt", b"fine", 0),
        (b"good.txt", b"dup", 0),
    ];
    let z = write(tmp.path(), "h.zip", &raw_zip(&raw));
    assert_eq!(names(&vfs, &root(&z)), ["good.txt"]);
    // The zip reader keeps one of two same-named entries; listing and
    // reading agree on which.
    let text = read_all(&vfs, &at(&z, "good.txt"));
    assert!(text == "fine" || text == "dup", "{text}");
}

#[test]
fn links_are_listed_but_never_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let t = write(
        tmp.path(),
        "l.tar",
        &tar(&[Link("passwd", "/etc/passwd"), Link("up", "../../x")]),
    );
    let vfs = Vfs::default();
    let link = at(&t, "passwd");
    assert!(matches!(
        vfs.stat(&link).unwrap().kind,
        VfsKind::Symlink { .. }
    ));
    assert!(vfs.open(&link).is_err());
    let err = vfs.materialize(&link, &no()).unwrap_err();
    assert!(err.to_string().contains("not followed"), "{err}");
}

#[test]
fn overlapping_zip_entries_are_refused_as_a_bomb() {
    let tmp = tempfile::tempdir().unwrap();
    let mut bytes = raw_zip(&[(b"a", b"0123456789", 0), (b"b", b"0123456789", 0)]);
    // Point the second central-directory entry at the first local header.
    let cd = bytes
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x01, 0x02])
        .unwrap();
    bytes[cd + 42..cd + 46].copy_from_slice(&0u32.to_le_bytes());
    let z = write(tmp.path(), "bomb.zip", &bytes);
    let err = Vfs::default()
        .backend(&Location::Local(z), &no())
        .err()
        .expect("refused");
    assert!(is_limit_error(&err), "{err}");
}

#[test]
fn decompression_ratio_and_size_limits_stop_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let zeros = vec![0u8; 4 << 20];
    let limits = Limits {
        max_ratio: 50,
        ratio_grace: 64 << 10,
        ..Limits::default()
    };
    let vfs = Vfs::new(limits);
    // A compressed tar whose index scan already runs into the ratio.
    let t = write(
        tmp.path(),
        "bomb.tar.gz",
        &compress(&tar(&[File("zeros", zeros.clone())]), Compression::Gzip),
    );
    let err = vfs.backend(&Location::Local(t), &no()).err().expect("bomb");
    assert!(is_limit_error(&err), "{err}");
    // A zip entry stops while being read.
    let z = write(
        tmp.path(),
        "bomb.zip",
        &zip(&[File("zeros", zeros.clone())]),
    );
    let mut sink = Vec::new();
    let err = vfs
        .open(&at(&z, "zeros"))
        .unwrap()
        .read_to_end(&mut sink)
        .unwrap_err();
    assert!(is_limit_error(&err), "{err}");
    // The total limit bounds temporary copies.
    let small = Vfs::new(Limits {
        max_total: 1000,
        ..Limits::default()
    });
    let err = small.materialize(&at(&z, "zeros"), &no()).unwrap_err();
    assert!(is_limit_error(&err), "{err}");
    assert_eq!(
        std::fs::read_dir(small.temp_dir().unwrap())
            .unwrap()
            .count(),
        0,
        "no partial copy is left"
    );
}

#[test]
fn too_many_entries_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let members: Vec<Member> = vec![file("a", "1"), file("b", "2"), file("c", "3")];
    let t = write(tmp.path(), "many.tar", &tar(&members));
    let vfs = Vfs::new(Limits {
        max_entries: 3,
        ..Limits::default()
    });
    let err = vfs.backend(&Location::Local(t), &no()).err().expect("cap");
    assert!(err.to_string().contains("more than 3 entries"), "{err}");
}

#[test]
fn encrypted_entries_are_listed_and_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let z = write(
        tmp.path(),
        "enc.zip",
        &raw_zip(&[
            (b"secret.txt", b"xxxxxxxxxxxxxxxx", 1),
            (b"plain.txt", b"ok", 0),
        ]),
    );
    let vfs = Vfs::default();
    let e = vfs.stat(&at(&z, "secret.txt")).unwrap();
    assert!(e.encrypted);
    let err = vfs.open(&at(&z, "secret.txt")).err().expect("refused");
    assert!(err.to_string().contains("encrypted"), "{err}");
    assert_eq!(read_all(&vfs, &at(&z, "plain.txt")), "ok");
}

#[test]
fn broken_archives_are_errors_not_panics() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = Vfs::default();
    let good = compress(&tar(&sample()), Compression::Gzip);
    let cut = write(tmp.path(), "cut.tar.gz", &good[..good.len() / 2]);
    assert!(vfs.backend(&Location::Local(cut), &no()).is_err());
    let z = zip(&sample());
    let cut = write(tmp.path(), "cut.zip", &z[..z.len() - 30]);
    assert!(vfs.backend(&Location::Local(cut), &no()).is_err());
    let junk = write(
        tmp.path(),
        "junk.zip",
        b"PK\x03\x04 this is not a zip at all",
    );
    assert!(vfs.backend(&Location::Local(junk), &no()).is_err());
    let text = write(tmp.path(), "plain.txt", b"just text");
    assert_eq!(detect(&text).unwrap(), None);
    assert!(vfs.backend(&Location::Local(text), &no()).is_err());
    // A corrupted byte in a zip entry fails its checksum.
    let mut z = raw_zip(&[(b"f.txt", b"some content", 0)]);
    let at_data = 30 + 5;
    z[at_data] ^= 0xff;
    let bad = write(tmp.path(), "crc.zip", &z);
    let mut out = String::new();
    assert!(
        vfs.open(&at(&bad, "f.txt"))
            .unwrap()
            .read_to_string(&mut out)
            .is_err()
    );
}

#[test]
fn cancel_stops_opening_an_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let t = write(
        tmp.path(),
        "c.tar.gz",
        &compress(&tar(&sample()), Compression::Gzip),
    );
    let cancel = AtomicBool::new(true);
    let err = Vfs::default()
        .backend(&Location::Local(t), &cancel)
        .err()
        .expect("cancelled");
    assert!(farm_core::vfs::is_cancelled(&err), "{err}");
}

#[test]
#[cfg_attr(windows, ignore = "7-Zip layout differs; Windows gap, see PLAN.md")]
fn external_tool_reads_7z_when_installed() {
    let Some(tool) = farm_core::vfs::find_tool() else {
        eprintln!("skipped: no 7z/7zz/7za/bsdtar on PATH");
        return;
    };
    if tool.kind != farm_core::vfs::ToolKind::SevenZip {
        eprintln!("skipped: only bsdtar found; it cannot create a 7z here");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("docs")).unwrap();
    std::fs::write(src.join("docs/readme.txt"), "hello archive").unwrap();
    std::fs::write(src.join("top.txt"), "top level").unwrap();
    let archive = tmp.path().join("t.7z");
    let status = std::process::Command::new(&tool.program)
        .arg("a")
        .arg(&archive)
        .arg("docs")
        .arg("top.txt")
        .current_dir(&src)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(detect(&archive).unwrap(), Some(ArchiveFormat::SevenZip));
    let vfs = Vfs::default();
    assert_eq!(names(&vfs, &root(&archive)), ["docs", "top.txt"]);
    assert_eq!(
        read_all(&vfs, &at(&archive, "docs/readme.txt")),
        "hello archive"
    );
}
