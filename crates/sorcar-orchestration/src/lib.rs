//! Runs, task DAG and dispatch on SO: Orca's coordinator/worker orchestration executed as SO runs.
//!
//! See `DESIGN.md` next to this crate's manifest for the ownership split and the SO mapping.

pub mod backend;
pub mod error;
pub mod model;

pub use error::{OrchError, Result};
