//! Consolidated integration test binary.
#[cfg(unix)]
mod smoke_support;
#[cfg(unix)]
#[path = "../../../sorcar-terminal/tests/support/home.rs"]
mod terminal_home;

#[cfg(unix)]
mod smoke;
