//! Thin adapter over the SO daemon's `so_supervisor::SupervisorClient`.
//!
//! sorcar is a `SupervisorClient`-only client of the per-user `so daemon`
//! (docs/adr/0002-orca-vs-so.md). This crate provides:
//!
//! * [`SoConfig`]: how to reach (and autostart) the daemon, cross-platform;
//! * [`SoConnection`]: the managed, reconnecting, clone-able connection (RPC-013) with typed
//!   calls and a live [`SoEvent`] stream;
//! * [`exec`]: launching an agent under an SO account via `so exec` (TERM-014);
//! * [`SoError`]: errors that keep SO's JSON-RPC codes;
//! * [`session`]: run-scoped and operator connections for orchestration;
//! * `testing` (feature `test-support`, Unix): a real in-process SO supervisor over a temp
//!   config dir with scripted fake-harness accounts.

mod config;
mod connection;
mod error;
pub mod exec;
mod methods;
pub mod runs;
pub mod session;
#[cfg(all(unix, feature = "test-support"))]
pub mod testing;

pub use config::{DEFAULT_CLIENT_NAME, DEFAULT_CONNECT_TIMEOUT, SoConfig};
pub use connection::{SoConnection, SoEvent};
pub use error::SoError;
pub use exec::{AccountLaunch, exec_argv};
pub use so_supervisor::SupervisorClient;
