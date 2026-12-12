//! The `sorcar` CLI: command specification, argument parsing, help, output formatting, and the
//! runtime executor that talks to the JSON-RPC runtime.

pub mod args;
pub mod compose;
pub mod exit;
pub mod help;
pub mod output;
pub mod run;
pub mod runtime_exec;
pub mod spec;
pub mod suggest;
pub mod text;
