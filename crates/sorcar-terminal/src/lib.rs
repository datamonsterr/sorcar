//! Headless PTY sessions and VT emulation.
//!
//! PTYs live in the detached `sorcar-ptyd` process (ADR-0002). Clients use [`client`] to attach
//! over a local socket (Unix socket on unix, named pipe on Windows), read scrollback and live
//! output, send input and resize, and reattach after a restart.

pub mod agent;
pub mod client;
pub mod daemon;
pub mod emulator;
pub mod env;
pub mod input;
pub mod launch;
pub mod output;
pub mod protocol;
pub mod session;
pub mod shell;
pub mod title;
pub mod utf8;
