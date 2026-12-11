//! Process helpers shared by the xtask subcommands.

use std::path::Path;
use std::process::{Command, Stdio};

/// Runs `cargo <args>` in `root`, streaming output. Errors if it fails to start or exits non-zero.
pub fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
    eprintln!("$ cargo {}", args.join(" "));
    let status = Command::new(cargo_bin())
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`cargo {}` failed ({status})", args.join(" ")))
    }
}

/// Runs `cargo <args>` in `root` and returns its stdout. Stderr is passed through.
pub fn cargo_output(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(cargo_bin())
        .args(args)
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "`cargo {}` failed ({})",
            args.join(" "),
            output.status
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("non-UTF-8 output from cargo: {e}"))
}

/// True when `cargo <subcommand> --version` runs successfully, i.e. the plugin is installed.
pub fn cargo_has(subcommand: &str) -> bool {
    Command::new(cargo_bin())
        .args([subcommand, "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// True when running under CI (GitHub Actions sets `CI=true`).
pub fn in_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "false" && v != "0")
}

fn cargo_bin() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}
