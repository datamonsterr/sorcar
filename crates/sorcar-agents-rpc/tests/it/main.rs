//! Consolidated integration test binary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(unix)]
mod support;

#[cfg(unix)]
mod account_rpc;
#[cfg(unix)]
mod chat_rpc;
#[cfg(unix)]
mod rpc_lazy;
