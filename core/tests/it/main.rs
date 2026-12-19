//! All integration tests of the crate in one binary (one link instead of
//! one per file). Tests that change the process environment stay in their
//! own files beside this directory.

#![allow(dead_code)]

mod jobs_common;
mod vfs_common;

mod associations;
mod attrs_links;
mod attrs_swap_race;
mod bookmarks;
mod checkpoint;
mod checksum;
mod checksum_hostile;
mod command_line;
mod command_line_roundtrip;
mod compare;
mod compare_sync_jobs;
mod config_file;
mod config_fuzz;
mod diff_roundtrip;
mod dirsize;
mod docs_extraction;
mod entry_reading;
mod fileops_edge_cases;
mod fileops_helpers;
mod find;
mod find_vs_bruteforce;
mod frecency;
mod glob_masks;
mod glob_vs_reference;
mod jobs_copy;
mod jobs_delete_mount;
mod jobs_delete_race;
mod jobs_delete_swap_stress;
mod jobs_delete_trash;
mod jobs_move;
mod jobs_queue;
mod jobs_random_trees;
mod keymap_config;
mod panel_model;
mod panel_navigation;
mod panel_refresh;
mod panel_scale;
mod panel_selection;
mod panel_sort;
mod panel_temporary;
mod panel_tree;
mod panel_view_modes;
mod rename_batches;
mod rename_multi;
mod sftp_connect;
mod sftp_hostkeys;
mod sftp_jobs;
mod state_formats;
mod textedit;
mod textedit_syntax;
mod textenc;
mod undo;
mod undo_batches;
mod vfs_extract_pack_links;
mod vfs_jobs;
mod vfs_panel;
mod vfs_read;
mod viewer_large;
mod viewer_navigation;
mod viewer_render;
mod viewer_search;
mod viewer_search_task;
mod viewer_syntax;
mod watch_dirwatcher;
mod watch_symlink_spellings;

/// A fresh temporary directory, removed when dropped.
pub fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().expect("temporary directory")
}
