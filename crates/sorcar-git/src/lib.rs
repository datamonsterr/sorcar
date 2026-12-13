//! Git worktree and repository operations.
//!
//! Everything shells out to the `git` CLI through [`runner::Git`], as Orca does: the CLI runs
//! hooks (pre-commit), honours user config (textconv, safe.directory, credential helpers) and
//! supports every worktree operation, which pure-Rust implementations do not fully cover.

pub mod actions;
pub mod branch;
pub mod changes;
pub mod commit;
pub mod diff;
pub mod projects;
pub mod runner;
pub mod stage;
pub mod status;
pub mod worktree;
pub mod worktree_list;

#[cfg(any(test, feature = "test-support"))]
pub mod test_repo;

#[cfg(test)]
mod env_isolation_tests;

pub use runner::{Git, GitError};
