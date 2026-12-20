//! farm's terminal user interface: the [`app::App`] state machine, its
//! rendering ([`ui`]) and the terminal runtime that drives both.

pub mod app;
pub mod cli;
pub mod completions;
pub mod editor_keymap;
pub mod event;
pub mod graphics;
pub mod keymap;
pub mod keys;
pub mod layout;
pub mod manpage;
pub mod placeholders;
pub mod quadrants;
pub mod runtime;
pub mod settings;
pub mod shell;
pub mod style;
pub mod syntax_style;
pub mod term;
pub mod text;
pub mod theme;
pub mod ui;
