//! Thin adapter over the SO daemon's `so_supervisor::SupervisorClient`.
//!
//! SO's client connects over a Unix socket, so the adapter is empty on Windows.

#[cfg(unix)]
pub use so_supervisor::SupervisorClient;
