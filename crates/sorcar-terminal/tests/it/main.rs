//! Consolidated integration test binary.
mod support;

mod emulator;
#[cfg(unix)]
mod launch;
#[cfg(windows)]
mod launch_windows;
mod protocol;
mod protocol_messages;
mod session;
