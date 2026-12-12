//! Consolidated integration test binary.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

#[cfg(unix)]
mod support;

#[cfg(unix)]
mod account_rpc;
#[cfg(unix)]
mod chat_rpc;
#[cfg(unix)]
mod rpc_lazy;
