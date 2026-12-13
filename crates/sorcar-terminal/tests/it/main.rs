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
mod term_002_oracle_replay;
mod term_003_oracle_replay;
mod term_007_oracle_replay;
mod term_010_oracle_replay;
mod term_012_oracle_replay;
mod term_016_oracle_replay;
mod term_017_oracle_replay;
mod term_020_oracle_replay;
mod term_022_oracle_replay;
