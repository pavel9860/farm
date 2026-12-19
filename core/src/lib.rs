//! farm-core: panel data model. Platform-agnostic -- no rendering, no
//! terminal I/O. See spec/tool-specification-v0.1.md for requirement IDs
//! referenced in doc comments throughout this crate.

pub mod associate;
pub mod attrs;
pub mod bookmarks;
pub mod checkpoint;
pub mod checksum;
pub mod command_line;
pub mod compare;
pub mod config;
pub mod diff;
pub mod dir_history;
pub mod dirsize;
pub mod dispatch;
pub mod docs;
pub mod drives;
pub mod entry;
pub mod fileops;
pub mod find;
pub mod frecency;
#[cfg(unix)]
mod fsat;
pub mod git;
pub mod glob;
pub mod jobs;
pub mod links;
mod os_bytes;
pub mod panel;
pub mod platform;
pub mod protect;
pub mod rename;
pub mod selection;
pub mod sort;
pub mod state;
pub mod textedit;
pub mod textedit_syntax;
pub mod textenc;
pub mod tree;
pub mod undo;
pub mod vfs;
pub mod view;
pub mod viewer;
pub mod watch;
pub mod zoxide;
