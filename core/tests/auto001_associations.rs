//! File associations: built-in defaults, last-matching-rule-wins, full
//! mask syntax, and SystemDefault for unknown files.

use farm_core::associate::{Association, AssociationTable};
use farm_core::glob::Mask;
use std::ffi::OsStr;

fn resolve<'a>(table: &'a AssociationTable, name: &str) -> &'a Association {
    table.resolve(OsStr::new(name))
}

#[test]
fn defaults_view_text_and_hand_everything_else_to_the_system() {
    let table = AssociationTable::default();
    assert_eq!(resolve(&table, "notes.txt"), &Association::InternalViewer);
    assert_eq!(
        resolve(&table, "README.MD"),
        &Association::InternalViewer,
        "case-insensitive"
    );
    assert_eq!(resolve(&table, "photo.jpg"), &Association::SystemDefault);
    assert_eq!(resolve(&table, "Makefile"), &Association::SystemDefault);
}

#[test]
fn empty_table_resolves_everything_to_system_default() {
    let table = AssociationTable::empty();
    assert_eq!(resolve(&table, "notes.txt"), &Association::SystemDefault);
}

#[test]
fn later_rules_win() {
    let mut table = AssociationTable::new();
    table.add_rule(
        Mask::new("*.txt").unwrap(),
        Association::ExternalCommand("less".into()),
    );
    assert_eq!(
        resolve(&table, "a.txt"),
        &Association::ExternalCommand("less".into())
    );
    assert_eq!(
        resolve(&table, "a.md"),
        &Association::InternalViewer,
        "other defaults untouched"
    );

    table.add_rule(Mask::new("*").unwrap(), Association::SystemDefault);
    assert_eq!(resolve(&table, "a.txt"), &Association::SystemDefault);
}

#[test]
fn rules_use_the_full_mask_syntax() {
    let mut table = AssociationTable::empty();
    table
        .add_rule_str(
            "*.jpg,*.png|thumb*",
            Association::ExternalCommand("feh".into()),
        )
        .unwrap();
    assert_eq!(
        resolve(&table, "Photo.PNG"),
        &Association::ExternalCommand("feh".into())
    );
    assert_eq!(resolve(&table, "thumb.png"), &Association::SystemDefault);
    assert!(
        table
            .add_rule_str("[oops", Association::InternalViewer)
            .is_err()
    );
}
