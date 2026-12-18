//! Tree panel model: opens expanded along the cwd, reads only what is
//! expanded, guards symlink cycles, follows the hidden flag, searches
//! loaded nodes.

#[cfg(unix)]
use farm_core::tree::FsLister;
use farm_core::tree::{DirLister, DirTree, LoadState, TreeChild};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A lister over an in-memory tree that records every directory read.
struct FakeLister {
    dirs: HashMap<PathBuf, Vec<TreeChild>>,
    reads: Mutex<Vec<PathBuf>>,
}

fn child(name: &str) -> TreeChild {
    TreeChild {
        name: name.into(),
        hidden: name.starts_with('.'),
        symlink: false,
        canonical: None,
    }
}

fn link(name: &str, target: &str) -> TreeChild {
    TreeChild {
        name: name.into(),
        hidden: false,
        symlink: true,
        canonical: Some(PathBuf::from(target)),
    }
}

impl FakeLister {
    fn new(spec: &[(&str, Vec<TreeChild>)]) -> FakeLister {
        FakeLister {
            dirs: spec
                .iter()
                .map(|(d, c)| (PathBuf::from(d), c.clone()))
                .collect(),
            reads: Mutex::new(Vec::new()),
        }
    }

    fn reads(&self) -> Vec<PathBuf> {
        self.reads.lock().unwrap().clone()
    }
}

impl DirLister for FakeLister {
    fn list(&self, dir: &Path) -> io::Result<Vec<TreeChild>> {
        self.reads.lock().unwrap().push(dir.to_path_buf());
        self.dirs
            .get(dir)
            .cloned()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

fn load(tree: &mut DirTree, lister: &impl DirLister, dirs: Vec<PathBuf>) {
    for dir in dirs {
        let result = lister.list(&dir);
        tree.apply(&dir, result);
    }
}

fn shown(tree: &DirTree) -> Vec<String> {
    tree.rows()
        .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
        .collect()
}

fn fixture() -> FakeLister {
    FakeLister::new(&[
        ("/", vec![child("usr"), child("home"), child("etc")]),
        ("/home", vec![child("me"), child("guest")]),
        (
            "/home/me",
            vec![child("src"), child(".cache"), child("docs")],
        ),
        ("/home/me/src", vec![child("farm"), child("Zed")]),
        ("/home/me/src/farm", vec![child("core")]),
        ("/home/me/docs", vec![child("letters")]),
        ("/usr", vec![child("lib")]),
    ])
}

#[test]
fn opens_expanded_along_the_cwd_reading_only_that_path() {
    let lister = fixture();
    let (mut tree, chain) = DirTree::open(Path::new("/home/me/src"), true);
    assert_eq!(
        chain,
        ["/", "/home", "/home/me", "/home/me/src"].map(PathBuf::from)
    );
    assert!(tree.revealing());
    load(&mut tree, &lister, chain);
    assert_eq!(
        lister.reads(),
        ["/", "/home", "/home/me", "/home/me/src"].map(PathBuf::from)
    );
    assert_eq!(
        shown(&tree),
        [
            "/",
            "  etc",
            "  home",
            "    guest",
            "    me",
            "      .cache",
            "      docs",
            "      src",
            "        farm",
            "        Zed",
            "  usr",
        ]
    );
    assert_eq!(tree.selected_path(), Some(Path::new("/home/me/src")));
    assert!(!tree.revealing());
}

#[test]
fn expanding_reads_once_and_collapsing_reads_nothing() {
    let lister = fixture();
    let (mut tree, chain) = DirTree::open(Path::new("/home/me"), true);
    load(&mut tree, &lister, chain);
    let before = lister.reads().len();

    let docs = tree
        .rows()
        .position(|r| r.path == Path::new("/home/me/docs"))
        .unwrap();
    tree.set_cursor(docs);
    let request = tree.expand_or_enter();
    assert_eq!(request, Some(PathBuf::from("/home/me/docs")));
    assert_eq!(tree.rows().nth(docs).unwrap().state, &LoadState::Loading);
    assert_eq!(tree.expand(), None, "no second read while loading");
    load(&mut tree, &lister, request.into_iter().collect());
    assert_eq!(lister.reads().len(), before + 1);
    assert!(shown(&tree).contains(&"        letters".to_string()));

    tree.collapse_or_parent();
    assert!(!shown(&tree).contains(&"        letters".to_string()));
    assert_eq!(tree.expand(), None, "already loaded: expands in place");
    assert!(shown(&tree).contains(&"        letters".to_string()));
    tree.collapse_or_parent();
    tree.collapse_or_parent();
    assert_eq!(tree.selected_path(), Some(Path::new("/home/me")));
    assert_eq!(
        lister.reads().len(),
        before + 1,
        "no reads for unexpanded dirs"
    );
    // usr, guest, src, .cache were never read.
    for never in ["/usr", "/home/guest", "/home/me/src", "/home/me/.cache"] {
        assert!(!lister.reads().contains(&PathBuf::from(never)), "{never}");
    }
}

#[test]
fn right_moves_into_an_expanded_node_and_left_goes_to_the_parent() {
    let lister = fixture();
    let (mut tree, chain) = DirTree::open(Path::new("/home"), true);
    load(&mut tree, &lister, chain);
    assert_eq!(tree.selected_path(), Some(Path::new("/home")));
    assert_eq!(tree.expand_or_enter(), None);
    assert_eq!(tree.selected_path(), Some(Path::new("/home/guest")));
    tree.collapse_or_parent();
    assert_eq!(tree.selected_path(), Some(Path::new("/home")));
    tree.collapse_or_parent();
    assert_eq!(shown(&tree), ["/", "  etc", "  home", "  usr"]);
}

#[test]
fn symlink_cycles_are_shown_but_never_expanded() {
    let lister = FakeLister::new(&[
        ("/", vec![child("a")]),
        (
            "/a",
            vec![
                child("b"),
                link("loop", "/a"),
                link("up", "/"),
                link("ok", "/z"),
            ],
        ),
        ("/a/b", vec![link("back", "/a")]),
    ]);
    let (mut tree, chain) = DirTree::open(Path::new("/a/b"), true);
    load(&mut tree, &lister, chain);
    let rows: Vec<(String, bool, bool)> = tree
        .rows()
        .map(|r| (r.name.to_owned(), r.symlink, r.cycle))
        .collect();
    assert!(rows.contains(&("loop".into(), true, true)));
    assert!(rows.contains(&("up".into(), true, true)));
    assert!(rows.contains(&("back".into(), true, true)));
    assert!(rows.contains(&("ok".into(), true, false)));
    for name in ["loop", "up", "back"] {
        let at = tree.rows().position(|r| r.name == name).unwrap();
        tree.set_cursor(at);
        assert_eq!(tree.expand(), None, "{name} must not expand");
        assert_eq!(tree.expand_or_enter(), None);
    }
    let ok = tree.rows().position(|r| r.name == "ok").unwrap();
    tree.set_cursor(ok);
    assert_eq!(tree.expand(), Some(PathBuf::from("/a/ok")));
}

#[test]
fn hidden_directories_follow_the_flag_except_on_the_opened_path() {
    let lister = FakeLister::new(&[
        ("/", vec![child("h")]),
        ("/h", vec![child(".config"), child(".git"), child("work")]),
        ("/h/.config", vec![child("farm")]),
    ]);
    let (mut tree, chain) = DirTree::open(Path::new("/h/.config"), false);
    load(&mut tree, &lister, chain);
    assert_eq!(
        shown(&tree),
        ["/", "  h", "    .config", "      farm", "    work"]
    );
    assert_eq!(tree.selected_path(), Some(Path::new("/h/.config")));
    tree.set_show_hidden(true);
    assert_eq!(
        shown(&tree),
        [
            "/",
            "  h",
            "    .config",
            "      farm",
            "    .git",
            "    work"
        ]
    );
    let git = tree.rows().position(|r| r.name == ".git").unwrap();
    tree.set_cursor(git);
    tree.set_show_hidden(false);
    assert_eq!(
        tree.selected_path(),
        Some(Path::new("/h")),
        "falls back to the parent"
    );
}

#[test]
fn search_finds_loaded_nodes_and_expands_their_ancestors() {
    let lister = fixture();
    let (mut tree, chain) = DirTree::open(Path::new("/home/me/src"), true);
    load(&mut tree, &lister, chain);
    tree.set_cursor(0);
    assert!(tree.search("ZE", false));
    assert_eq!(tree.selected_path(), Some(Path::new("/home/me/src/Zed")));
    // Collapse /home, then search for something inside it.
    let home = tree.rows().position(|r| r.name == "home").unwrap();
    tree.set_cursor(home);
    tree.collapse_or_parent();
    assert!(!shown(&tree).iter().any(|r| r.trim() == "docs"));
    assert!(tree.search("doc", false));
    assert_eq!(tree.selected_path(), Some(Path::new("/home/me/docs")));
    assert!(
        !tree.search("letters", false),
        "unloaded nodes are not searched"
    );
    assert!(!tree.search("lib", false));
    // The next match wraps around past the end.
    let last = tree.len() - 1;
    tree.set_cursor(last);
    assert_eq!(tree.selected_path(), Some(Path::new("/usr")));
    assert!(tree.search("e", true));
    assert_eq!(tree.selected_path(), Some(Path::new("/etc")));
}

#[test]
fn read_failures_are_kept_on_the_node() {
    let lister = FakeLister::new(&[("/", vec![child("locked")])]);
    let (mut tree, chain) = DirTree::open(Path::new("/"), true);
    load(&mut tree, &lister, chain);
    tree.set_cursor(1);
    let request = tree.expand();
    load(&mut tree, &lister, request.into_iter().collect());
    assert!(matches!(
        tree.rows().nth(1).unwrap().state,
        LoadState::Failed(_)
    ));
    assert_eq!(tree.expand(), None);
}

#[cfg(unix)]
#[test]
fn the_filesystem_lister_reports_dirs_and_symlinked_dirs_only() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::create_dir(root.join(".hid")).unwrap();
    std::fs::write(root.join("file"), "").unwrap();
    std::os::unix::fs::symlink(&root, root.join("self")).unwrap();
    std::os::unix::fs::symlink(root.join("file"), root.join("filelink")).unwrap();
    std::os::unix::fs::symlink(root.join("gone"), root.join("broken")).unwrap();
    let mut got = FsLister.list(&root).unwrap();
    got.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = got
        .iter()
        .map(|c| c.name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [".hid", "self", "sub"]);
    assert!(got[0].hidden && !got[0].symlink);
    assert!(got[1].symlink);
    assert_eq!(got[1].canonical.as_deref(), Some(root.as_path()));

    let (mut tree, chain) = DirTree::open(&root.join("sub"), true);
    for dir in chain {
        let r = FsLister.list(&dir);
        tree.apply(&dir, r);
    }
    let me = tree.rows().find(|r| r.name == "self").unwrap();
    assert!(me.cycle, "a link to an ancestor is a cycle");
}
