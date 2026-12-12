//! Consolidated integration test binary.
mod smoke_support;
#[path = "../../../sorcar-terminal/tests/support/home.rs"]
mod terminal_home;

#[cfg(unix)]
mod smoke;
