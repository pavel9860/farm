//! Attribute changes (recursive, never through symlinks) and link
//! creation.

use farm_core::attrs::AttrChange;
use farm_core::links::relative_path;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use {
    farm_core::attrs,
    farm_core::links::{LinkKind, create_link, link_text},
    std::fs,
    std::sync::atomic::AtomicBool,
    std::time::{Duration, UNIX_EPOCH},
    tempfile::TempDir,
};

#[test]
fn relative_paths() {
    let r = |a: &str, b: &str| relative_path(Path::new(a), Path::new(b));
    assert_eq!(r("/a/b", "/a/b/c/f"), PathBuf::from("c/f"));
    assert_eq!(r("/a/b/x", "/a/b/f"), PathBuf::from("../f"));
    assert_eq!(r("/a/b/x/y", "/a/c/f"), PathBuf::from("../../../c/f"));
    assert_eq!(r("/a", "/a"), PathBuf::from("."));
    assert_eq!(r("/", "/etc/f"), PathBuf::from("etc/f"));
    assert_eq!(r("/a/./b/../c", "/a/c/d/../f"), PathBuf::from("f"));
    assert_eq!(r("x/y", "x/z"), PathBuf::from("../z"));
}

#[test]
fn mode_change_math() {
    let c = AttrChange {
        set: 0o4011,
        clear: 0o0644,
        ..AttrChange::default()
    };
    assert_eq!(c.apply_to_mode(0o0755), 0o4111);
    assert!(!c.is_empty());
    assert!(AttrChange::default().is_empty());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn set_mode(p: &Path, m: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
    }

    #[test]
    fn recursive_apply_does_not_follow_symlinks() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("a"), "a").unwrap();
        fs::write(root.join("sub/b"), "b").unwrap();
        fs::write(outside.join("o"), "o").unwrap();
        symlink(&outside, root.join("dirlink")).unwrap();
        symlink(outside.join("o"), root.join("filelink")).unwrap();
        for p in [&root, &root.join("sub"), &outside] {
            set_mode(p, 0o755);
        }
        for p in [root.join("a"), root.join("sub/b"), outside.join("o")] {
            set_mode(&p, 0o644);
        }
        let mtime = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let change = AttrChange {
            set: 0o020,
            clear: 0o004,
            mtime: Some(mtime),
            ..AttrChange::default()
        };
        let cancel = AtomicBool::new(false);
        let report = attrs::apply(std::slice::from_ref(&root), &change, true, &cancel).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.changed, 6, "root, a, dirlink, filelink, sub, sub/b");
        assert_eq!(mode(&root), 0o771);
        assert_eq!(mode(&root.join("sub")), 0o771);
        assert_eq!(mode(&root.join("a")), 0o660);
        assert_eq!(mode(&root.join("sub/b")), 0o660);
        assert_eq!(mode(&outside), 0o755, "link target directory untouched");
        assert_eq!(
            mode(&outside.join("o")),
            0o644,
            "link target file untouched"
        );
        let mtime_of = |p: &Path| fs::symlink_metadata(p).unwrap().modified().unwrap();
        assert_eq!(mtime_of(&root.join("sub/b")), mtime);
        assert_eq!(mtime_of(&root.join("filelink")), mtime, "the link itself");
        assert_ne!(mtime_of(&outside.join("o")), mtime);
    }

    #[test]
    fn non_recursive_touches_only_the_listed_entries() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("d");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("f"), "f").unwrap();
        set_mode(&dir, 0o700);
        set_mode(&dir.join("f"), 0o600);
        let change = AttrChange {
            set: 0o055,
            ..AttrChange::default()
        };
        let cancel = AtomicBool::new(false);
        attrs::apply(std::slice::from_ref(&dir), &change, false, &cancel).unwrap();
        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&dir.join("f")), 0o600);
        let cancel = AtomicBool::new(true);
        assert!(attrs::apply(&[dir], &change, true, &cancel).is_err());
    }

    #[test]
    fn ownership_by_id_and_name() {
        assert_eq!(attrs::user_id("0").unwrap(), 0);
        assert_eq!(attrs::user_id("root").unwrap(), 0);
        assert_eq!(attrs::group_id("0").unwrap(), 0);
        assert!(attrs::user_id("no-such-user-farm-test").is_err());
        assert_eq!(attrs::user_name(0).as_deref(), Some("root"));
        let tmp = TempDir::new().unwrap();
        let f = tmp.path().join("f");
        fs::write(&f, "x").unwrap();
        let me = fs::metadata(&f).unwrap();
        let change = AttrChange {
            uid: Some(me.uid()),
            gid: Some(me.gid()),
            ..AttrChange::default()
        };
        let cancel = AtomicBool::new(false);
        let report = attrs::apply(std::slice::from_ref(&f), &change, false, &cancel).unwrap();
        assert!(report.errors.is_empty());
        let read = attrs::read(&f).unwrap();
        assert_eq!((read.uid, read.gid), (Some(me.uid()), Some(me.gid())));
    }

    #[test]
    fn links_of_each_kind() {
        let tmp = TempDir::new().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir_all(a.join("deep")).unwrap();
        fs::create_dir(&b).unwrap();
        let target = a.join("deep/file");
        fs::write(&target, "data").unwrap();

        let rel = b.join("rel");
        create_link(&target, &rel, LinkKind::SymbolicRelative).unwrap();
        assert_eq!(
            fs::read_link(&rel).unwrap(),
            PathBuf::from("../a/deep/file")
        );
        assert_eq!(fs::read_to_string(&rel).unwrap(), "data");

        let abs = b.join("abs");
        create_link(&target, &abs, LinkKind::SymbolicAbsolute).unwrap();
        assert_eq!(fs::read_link(&abs).unwrap(), target);

        let hard = b.join("hard");
        create_link(&target, &hard, LinkKind::Hard).unwrap();
        let ino = |p: &Path| fs::symlink_metadata(p).unwrap().ino();
        assert_eq!(ino(&hard), ino(&target));

        let err = create_link(&target, &hard, LinkKind::SymbolicRelative).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(ino(&hard), ino(&target), "existing entry not replaced");
        let err = create_link(&a, &b.join("dirhard"), LinkKind::Hard).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn relative_links_resolve_through_symlinked_directories() {
        let tmp = TempDir::new().unwrap();
        let real = tmp.path().join("real/x");
        fs::create_dir_all(&real).unwrap();
        fs::write(tmp.path().join("target"), "t").unwrap();
        let alias = tmp.path().join("alias");
        symlink(&real, &alias).unwrap();
        let text = link_text(
            &tmp.path().join("target"),
            &alias.join("link"),
            LinkKind::SymbolicRelative,
        )
        .unwrap();
        assert_eq!(text, PathBuf::from("../../target"));
        create_link(
            &tmp.path().join("target"),
            &alias.join("link"),
            LinkKind::SymbolicRelative,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(real.join("link")).unwrap(), "t");
    }
}
