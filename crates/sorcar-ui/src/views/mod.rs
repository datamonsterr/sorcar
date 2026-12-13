//! GPUI views rendering the [`crate::model`] view models.

pub mod board;
pub mod chat;
pub mod diff;
pub mod editor;
pub mod keys;
pub mod palette;
pub mod pane;
pub(crate) mod settings;
pub mod shell;
pub mod sidebar;
pub mod source_control;
pub mod status_bar;
pub mod terminal_grid;
pub mod terminal_ptyd;
pub mod terminal_slot;

#[cfg(test)]
mod terminal_tests;
pub(crate) mod workers;
