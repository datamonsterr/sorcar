//! Consolidated integration test binary.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

#[cfg(unix)]
mod acct_support;
mod common;
#[cfg(unix)]
mod service_support;

mod acct_007_oracle_replay;
mod acct_accounts;
#[cfg(unix)]
mod acct_canary;
#[cfg(unix)]
mod acct_manage;
mod acct_pure;
#[cfg(unix)]
mod acct_reserved_status;
#[cfg(unix)]
mod acct_service_list;
#[cfg(unix)]
mod acct_signin;
mod chat_008_oracle_replay;
mod chat_014_oracle_replay;
mod chat_017_oracle_replay;
mod chat_composer;
mod chat_followups;
mod chat_misc;
#[cfg(unix)]
mod chat_service_life;
#[cfg(unix)]
mod chat_service_run;
mod chat_store;
mod chat_transcript;
