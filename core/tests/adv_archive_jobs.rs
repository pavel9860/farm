//! Adversarial extract and pack jobs: link chains that leave the
//! destination, and files swapped for links while an archive is written.

#![cfg(unix)]

mod jobs_common;
mod vfs_common;

use farm_core::jobs::{ConflictPolicy, JobEvent, JobManager, JobSpec, PackFormat};
use farm_core::vfs::{Location, VPath, Vfs};
use jobs_common::run_ok;
use std::fs;
use std::path::Path;
use vfs_common::*;

fn at(path: &Path, inner: &str) -> Location {
    Location::Archive {
        archive: Box::new(Location::Local(path.to_path_buf())),
        inner: VPath::parse(inner).unwrap(),
    }
}

/// Where `link` (relative to `dir`) points once the kernel resolves it,
/// if it resolves.
fn resolved(dir: &Path, link: &str) -> Option<std::path::PathBuf> {
    fs::canonicalize(dir.join(link)).ok()
}

/// Links whose targets look inside lexically but leave the destination
/// through another link of the same archive (`y -> .`, `z -> y/y/../..`)
/// are not created; plain `..` targets that stay inside still are.
#[cfg(unix)]
#[test]
fn link_chains_never_lead_outside_the_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("base");
    fs::create_dir_all(&base).unwrap();
    let members = vec![
        file("sub/data.txt", "d"),
        Link("y", "."),
        Link("z", "y/y/../.."),
        Link("sub/w", "../y/../.."),
        Link("sub/up", "../sub/data.txt"),
    ];
    let a = write(&base, "chain.tar", &tar(&members));
    let dest = base.join("dest");
    let report = run_ok(
        JobSpec::Extract {
            vfs: Vfs::default(),
            sources: vec![at(&a, "")],
            dest: dest.clone(),
        },
        ConflictPolicy::Ask,
    );
    let root = fs::canonicalize(&dest).unwrap();
    for link in ["y", "z", "sub/w", "sub/up"] {
        if let Some(target) = resolved(&dest, link) {
            assert!(target.starts_with(&root), "{link} -> {}", target.display());
        }
    }
    assert_eq!(
        fs::read_link(dest.join("sub/up")).unwrap(),
        Path::new("../sub/data.txt")
    );
    assert!(fs::symlink_metadata(dest.join("z")).is_err(), "{report:?}");
    assert!(
        fs::symlink_metadata(dest.join("sub/w")).is_err(),
        "{report:?}"
    );
}

/// A file replaced by a link to something outside the selection after the
/// pack job listed it is not followed into the archive.
#[cfg(unix)]
#[test]
fn pack_never_follows_a_link_that_replaced_a_listed_file() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    // Incompressible, so writing it takes a while.
    let mut big = vec![0u8; 48 << 20];
    let mut x: u32 = 1;
    for b in big.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    fs::write(src.join("a.bin"), &big).unwrap();
    fs::write(src.join("b.txt"), "harmless").unwrap();
    let secret = tmp.path().join("secret.txt");
    fs::write(&secret, "XSECRETX").unwrap();
    let dest = tmp.path().join("out.tar.gz");
    let mut m = JobManager::new();
    let id = m.submit(
        JobSpec::Pack {
            sources: vec![src.clone()],
            dest: dest.clone(),
            format: PackFormat::TarGz,
        },
        ConflictPolicy::Ask,
    );
    let mut swapped = false;
    let report = loop {
        match jobs_common::next(&m) {
            JobEvent::Progress { progress, .. } if !swapped && progress.bytes_done > 0 => {
                fs::remove_file(src.join("b.txt")).unwrap();
                std::os::unix::fs::symlink(&secret, src.join("b.txt")).unwrap();
                swapped = true;
            }
            JobEvent::Progress { .. } => {}
            JobEvent::Error { .. } => m.answer_error(id, farm_core::jobs::ErrorAnswer::Skip),
            JobEvent::Finished { report, .. } => break report,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(swapped, "{report:?}");
    if dest.exists() {
        let bytes = fs::read(&dest).unwrap();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(&bytes[..]));
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            let mut text = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut text).unwrap();
            assert!(
                !String::from_utf8_lossy(&text).contains("SECRET"),
                "{} holds the secret",
                entry.path().unwrap().display()
            );
        }
    }
}
