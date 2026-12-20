//! All integration tests of the crate in one binary (one link instead of
//! one per file). Tests that change the process environment stay in their
//! own files beside this directory.

#![allow(dead_code)]

mod common;

mod archives;
mod ci_workflows;
mod cli_config;
mod config_app;
mod dirsizes;
mod docs;
mod docview;
mod drive_menu;
mod editor;
mod find;
mod find_panelize;
mod fuzz_keys;
mod jobs;
mod keymap;
mod navigation_bookmarks_jump;
mod panels;
mod placeholders;
mod previews;
mod render;
mod safety;
mod sftp;
mod slow_nav;
mod themes;
mod tools_ops;
mod tools_rename;
mod ui_commands;
mod undo;
mod viewer;

/// A fresh temporary directory, removed when dropped.
pub fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().expect("temporary directory")
}
