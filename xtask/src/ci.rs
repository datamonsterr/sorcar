//! `cargo xtask ci`: every repository rule, in order, stopping at the first failure.

use std::path::Path;

use crate::{build_env, features, layering, lint_size, util};

/// One gate step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    BuildEnv,
    Fmt,
    Clippy,
    Deny,
    Test,
    Features,
    LintSize,
    Layering,
}

/// The gate, in execution order. Cheap checks run first.
pub const STEPS: [Step; 8] = [
    Step::BuildEnv,
    Step::Fmt,
    Step::Clippy,
    Step::Deny,
    Step::Test,
    Step::Features,
    Step::LintSize,
    Step::Layering,
];

impl Step {
    /// Short name printed in the progress line.
    pub fn name(self) -> &'static str {
        match self {
            Step::BuildEnv => "build-env",
            Step::Fmt => "fmt",
            Step::Clippy => "clippy",
            Step::Deny => "deny",
            Step::Test => "test",
            Step::Features => "features",
            Step::LintSize => "lint-size",
            Step::Layering => "layering",
        }
    }
}

/// Runs every step; the first failure aborts the gate.
pub fn run(root: &Path) -> Result<(), String> {
    for (i, step) in STEPS.iter().enumerate() {
        eprintln!("==> [{}/{}] {}", i + 1, STEPS.len(), step.name());
        run_step(root, *step).map_err(|e| format!("gate step `{}` failed: {e}", step.name()))?;
    }
    eprintln!("==> gate passed");
    Ok(())
}

fn run_step(root: &Path, step: Step) -> Result<(), String> {
    match step {
        Step::BuildEnv => build_env::run(root),
        Step::Fmt => util::cargo(root, &["fmt", "--all", "--check"]),
        Step::Clippy => util::cargo(
            root,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--locked",
                "--",
                "-D",
                "warnings",
            ],
        ),
        Step::Deny => match tool_policy("deny", util::cargo_has("deny"), util::in_ci())? {
            true => util::cargo(root, &["deny", "check"]),
            false => Ok(()),
        },
        Step::Test => match tool_policy("nextest", util::cargo_has("nextest"), util::in_ci())? {
            true => util::cargo(root, &["nextest", "run", "--workspace", "--locked"]),
            false => util::cargo(root, &["test", "--workspace", "--locked"]),
        },
        Step::Features => features::run(root),
        Step::LintSize => lint_size::run(root),
        Step::Layering => layering::run(root),
    }
}

/// Decides whether to use an optional cargo plugin. Missing locally: warn and fall back.
/// Missing in CI: fail, because CI must run the full gate.
fn tool_policy(tool: &str, installed: bool, ci: bool) -> Result<bool, String> {
    match (installed, ci) {
        (true, _) => Ok(true),
        (false, true) => Err(format!(
            "cargo-{tool} is required in CI but is not installed"
        )),
        (false, false) => {
            eprintln!(
                "warning: cargo-{tool} is not installed; {}. Install it to run the full gate.",
                if tool == "nextest" {
                    "falling back to `cargo test`"
                } else {
                    "skipping"
                }
            );
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_run_in_the_documented_order() {
        let names: Vec<&str> = STEPS.iter().map(|s| s.name()).collect();
        assert_eq!(
            names,
            [
                "build-env",
                "fmt",
                "clippy",
                "deny",
                "test",
                "features",
                "lint-size",
                "layering"
            ]
        );
    }

    #[test]
    fn installed_tool_is_used() {
        assert_eq!(tool_policy("deny", true, false), Ok(true));
        assert_eq!(tool_policy("deny", true, true), Ok(true));
    }

    #[test]
    fn missing_tool_is_skipped_locally() {
        assert_eq!(tool_policy("deny", false, false), Ok(false));
    }

    #[test]
    fn missing_tool_fails_in_ci() {
        assert!(tool_policy("nextest", false, true).is_err());
    }
}
