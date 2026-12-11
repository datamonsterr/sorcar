//! Repository automation. `cargo xtask ci` is the single gate, run the same way locally and in CI.
#![allow(clippy::print_stdout)]

mod ci;
mod features;
mod hooks;
mod layering;
mod lint_size;
mod util;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <ci|features|lint-size|layering|install-hooks>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = workspace_root();
    let result = match args.first().map(String::as_str) {
        Some("ci") => ci::run(&root),
        Some("features") => features::run(&root),
        Some("lint-size") => lint_size::run(&root),
        Some("layering") => layering::run(&root),
        Some("install-hooks") => hooks::install(&root),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The workspace root: the parent of this crate's manifest directory.
fn workspace_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().map(PathBuf::from).unwrap_or(manifest)
}
