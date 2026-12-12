//! Runs, task DAG and dispatch on SO: Orca's coordinator/worker orchestration executed as SO runs.
//!
//! See `DESIGN.md` next to this crate's manifest for the ownership split and the SO mapping.

pub mod backend;
pub mod board;
pub mod dag;
pub mod deps_flag;
pub mod engine;
pub mod error;
#[cfg(any(test, feature = "test-fake"))]
pub mod fake;
pub mod listing;
pub mod model;
pub mod preamble;
pub mod so_backend;
pub mod store;

pub use error::{OrchError, Result};
