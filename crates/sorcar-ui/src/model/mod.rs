//! Window-free view models: all UI state and logic, testable without gpui.
//!
//! Nothing under `model` may use gpui; views in [`crate::views`] render these models.

pub mod board;
pub mod bridge;
pub mod chat;
pub mod editor;
pub mod files;
pub mod highlight;
pub mod keymap;
pub mod layout;
pub mod shell;
pub mod source_control;
pub mod terminal;
