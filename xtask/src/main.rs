//! Repository automation. `cargo xtask ci` is the single gate, run the same way locally and in CI.
#![allow(clippy::print_stdout, reason = "command-line output goes to stdout")]

mod allow_attrs;
mod allowlist;
mod build_env;
mod changed;
mod ci;
mod clean;
mod commit_lint;
#[cfg(test)]
mod deny_ignore;
mod doc_refs;
mod dup_types;
mod features;
mod hooks;
mod layering;
mod lint_size;
mod manifest;
mod policy;
mod release;
mod rules;
mod scan;
mod spawn;
mod sql;
mod test_discipline;
mod timer;
mod typed_ids;
mod ui;
mod ui_runtime;
mod util;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <ci [--fast] [--list] [--only a,b] [--skip a,b]|\
                     ci-policy|features|test-report|lint-size|layering|theme|components|dup-types|typed-ids|spawn|sql|\
                     allow-attrs|manifest|doc-refs|rules|build-env|install-hooks|\
                     clean-builds [--dry-run] [--idle-hours N] [--cap-gb N] [--repo PATH]|\
                     install-cleanup-timer|commit-lint <file>|commit-lint --message <text>|\
                     release-check [--config] [--tag vX.Y.Z]|\
                     bundle-config --binaries-dir DIR --out-dir DIR>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = workspace_root();
    let result = match args.first().map(String::as_str) {
        Some("ci") => ci::run(&root, &args[1..]),
        Some("ci-policy") => policy::run(&root),
        Some("features") => features::run(&root),
        Some("test-report") => test_discipline::report(&root),
        Some("lint-size") => lint_size::run(&root),
        Some("layering") => layering::run(&root),
        Some("theme") => ui::theme(&root),
        Some("components") => ui::components(&root),
        Some("dup-types") => dup_types::run(&root),
        Some("typed-ids") => typed_ids::run(&root),
        Some("spawn") => spawn::run(&root),
        Some("sql") => sql::run(&root),
        Some("allow-attrs") => allow_attrs::run(&root),
        Some("manifest") => manifest::run(&root),
        Some("doc-refs") => doc_refs::run(&root),
        Some("rules") => rules::run(&root),
        Some("build-env") => build_env::run(&root),
        Some("install-hooks") => hooks::install(&root),
        Some("clean-builds") => clean::run(&root, &args[1..]),
        Some("install-cleanup-timer") => timer::install(&root),
        Some("commit-lint") => commit_lint::run(&args[1..]),
        Some("release-check") => release::run(&root, &args[1..]),
        Some("bundle-config") => release::bundle_config(&root, &args[1..]),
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
