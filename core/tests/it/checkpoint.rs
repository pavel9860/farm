//! Checkpoints: snapshots that survive deletion and show what changed.

use farm_core::checkpoint::{self, ChangeKind, Options, changes, create};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::AtomicBool;

fn quiet(_: u64) {}

fn project(root: &Path) {
    fs::create_dir_all(root.join("src/deep")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("src/deep/lib.rs"), "pub fn a() {}\n").unwrap();
    fs::write(root.join("README.md"), "hello\n").unwrap();
    fs::write(root.join("big.bin"), vec![7u8; 3000]).unwrap();
}

fn opts() -> Options {
    Options {
        copy_below: 1000,
        ..Options::default()
    }
}

fn rels(list: &[checkpoint::Change]) -> Vec<(String, ChangeKind)> {
    list.iter()
        .map(|c| (c.rel.to_string_lossy().replace('\\', "/"), c.kind))
        .collect()
}

#[test]
fn deleting_the_folder_leaves_every_file_in_the_checkpoint() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    let store = tmp.path().join("store");
    project(&root);
    let cp = create(&root, &store, &opts(), &AtomicBool::new(false), &mut quiet).unwrap();

    fs::remove_dir_all(&root).unwrap();

    assert_eq!(
        fs::read_to_string(cp.tree().join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert_eq!(
        fs::read(cp.tree().join("big.bin")).unwrap(),
        vec![7u8; 3000]
    );
    assert_eq!(cp.entries, 6);
    assert_eq!(cp.copied, 13 + 14 + 6);
}

#[test]
fn a_small_file_rewritten_in_place_keeps_its_old_text() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();

    fs::write(root.join("README.md"), "changed\n").unwrap();

    assert_eq!(
        fs::read_to_string(cp.tree().join("README.md")).unwrap(),
        "hello\n"
    );
}

#[test]
fn a_large_file_replaced_by_a_new_file_keeps_the_old_data() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();

    fs::remove_file(root.join("big.bin")).unwrap();
    fs::write(root.join("big.bin"), vec![9u8; 3000]).unwrap();

    assert_eq!(
        fs::read(cp.tree().join("big.bin")).unwrap(),
        vec![7u8; 3000]
    );
}

#[test]
fn changes_lists_added_modified_and_deleted_and_nothing_else() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();
    let none = AtomicBool::new(false);
    assert!(changes(&cp, &none).unwrap().is_empty(), "unchanged folder");

    fs::write(root.join("README.md"), "changed\n").unwrap();
    fs::remove_file(root.join("src/deep/lib.rs")).unwrap();
    fs::write(root.join("new.txt"), "n").unwrap();
    fs::create_dir(root.join("added_dir")).unwrap();

    assert_eq!(
        rels(&changes(&cp, &none).unwrap()),
        vec![
            ("README.md".to_owned(), ChangeKind::Modified),
            ("added_dir".to_owned(), ChangeKind::Added),
            ("new.txt".to_owned(), ChangeKind::Added),
            ("src/deep/lib.rs".to_owned(), ChangeKind::Deleted),
        ]
    );
}

#[test]
fn same_size_edits_are_found_by_content() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();

    fs::write(root.join("README.md"), "HELLO\n").unwrap();
    let modified = fs::metadata(cp.tree().join("README.md"))
        .unwrap()
        .modified()
        .unwrap();
    fs::File::options()
        .write(true)
        .open(root.join("README.md"))
        .unwrap()
        .set_modified(modified)
        .unwrap();

    assert_eq!(
        rels(&changes(&cp, &AtomicBool::new(false)).unwrap()),
        vec![("README.md".to_owned(), ChangeKind::Modified)]
    );
}

#[test]
fn ignored_names_are_neither_taken_nor_reported() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(root.join("target/debug/out"), "x").unwrap();
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();
    assert!(!cp.tree().join("target").exists());

    fs::write(root.join("target/debug/out"), "y").unwrap();
    fs::create_dir_all(root.join("src/node_modules")).unwrap();

    assert!(changes(&cp, &AtomicBool::new(false)).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn symlinks_are_recreated_not_followed() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret"), "s").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let cp = create(
        &root,
        &tmp.path().join("s"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap();

    let snap = cp.tree().join("link");
    assert!(
        fs::symlink_metadata(&snap)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&snap).unwrap(), outside);
}

#[test]
fn a_store_inside_the_folder_is_refused() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    project(&root);
    let err = create(
        &root,
        &root.join("snaps"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    let err = create(
        &tmp.path().join("s"),
        &tmp.path().join("s/x"),
        &opts(),
        &AtomicBool::new(false),
        &mut quiet,
    )
    .unwrap_err();
    assert!(matches!(
        err.kind(),
        ErrorKind::NotFound | ErrorKind::InvalidInput
    ));
}

#[test]
fn cancelling_or_exceeding_the_copy_budget_leaves_nothing_behind() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    let store = tmp.path().join("s");
    project(&root);

    let err = create(&root, &store, &opts(), &AtomicBool::new(true), &mut quiet).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&store).unwrap().count(), 0);

    let tight = Options {
        copy_below: u64::MAX,
        max_copy_bytes: 10,
        ..opts()
    };
    let err = create(&root, &store, &tight, &AtomicBool::new(false), &mut quiet).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::StorageFull);
    assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
}

#[test]
fn list_is_newest_first_and_prune_keeps_the_newest() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    let other = tmp.path().join("other");
    let store = tmp.path().join("s");
    project(&root);
    project(&other);
    let stop = AtomicBool::new(false);
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(
            create(&root, &store, &opts(), &stop, &mut quiet)
                .unwrap()
                .id,
        );
    }
    create(&other, &store, &opts(), &stop, &mut quiet).unwrap();

    let canonical = root.canonicalize().unwrap();
    let mine = checkpoint::for_root(&store, &canonical);
    assert_eq!(mine.len(), 4);
    assert!(mine.windows(2).all(|w| w[0].created >= w[1].created));
    assert_eq!(checkpoint::list(&store).len(), 5);

    assert_eq!(checkpoint::prune(&store, &canonical, 2), 2);
    let left: Vec<String> = checkpoint::for_root(&store, &canonical)
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|id| ids.contains(id)));
    assert_eq!(
        checkpoint::list(&store).len(),
        3,
        "the other folder's checkpoint stays"
    );
    assert!(!checkpoint::list(&store).is_empty());
}

#[test]
fn covering_picks_the_innermost_folder_then_the_newest() {
    let tmp = crate::tmp();
    let root = tmp.path().join("proj");
    let store = tmp.path().join("s");
    project(&root);
    let stop = AtomicBool::new(false);
    let outer = create(&root, &store, &opts(), &stop, &mut quiet).unwrap();
    let inner_old = create(&root.join("src"), &store, &opts(), &stop, &mut quiet).unwrap();
    let inner_new = create(&root.join("src"), &store, &opts(), &stop, &mut quiet).unwrap();

    let main = outer.root.join("src/main.rs");
    assert_eq!(
        checkpoint::covering(&store, &main).unwrap().id,
        inner_new.id
    );
    assert_ne!(inner_old.id, inner_new.id);
    let readme = outer.root.join("README.md");
    assert_eq!(checkpoint::covering(&store, &readme).unwrap().id, outer.id);
    assert!(checkpoint::covering(&store, tmp.path()).is_none());
}
