//! `cargo xtask spawn`: only `sorcar-git` may spawn `git`, and `sorcar-core` may not spawn any
//! subprocesses (QUAL-005), gated by a shrink-only allowlist in `xtask/allow/spawn.txt`.

use std::path::Path;

use crate::allowlist::{Allowlist, Violation};
use crate::scan;

const ALLOWLIST_NAME: &str = "spawn";
const GIT_RUNNER_REL: &str = "crates/sorcar-git/src/runner.rs";

/// Runs the `spawn` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let violations = scan_workspace(root)?;
    list.check(ALLOWLIST_NAME, &violations)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted git/core process spawns ({} allowlisted)",
        list.keys.len()
    );
    Ok(())
}

/// Scans `crates/*/src/**/*.rs` (excluding test-support code) for forbidden process spawns.
pub(crate) fn scan_workspace(root: &Path) -> Result<Vec<Violation>, String> {
    let mut violations = Vec::new();
    for (krate, src_dir) in scan::crate_src_dirs(root)? {
        for path in scan::rust_files(&src_dir)? {
            if is_test_support(&src_dir, &path) {
                continue;
            }
            let rel = scan::rel_path(root, &path);
            let text = scan::read_to_string(&path)?;
            scan_file(&krate, &rel, &text, &mut violations);
        }
    }
    Ok(violations)
}

fn is_test_support(src_dir: &Path, path: &Path) -> bool {
    let is_test_repo = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "test_repo.rs");
    let under_src_testing = path
        .strip_prefix(src_dir)
        .is_ok_and(|p| p.starts_with("testing"));
    scan::has_dir_component(path, "tests")
        || scan::is_test_file_name(path)
        || is_test_repo
        || under_src_testing
}

fn scan_file(krate: &str, rel: &str, text: &str, out: &mut Vec<Violation>) {
    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if line.trim() == "#[cfg(test)]"
            && lines
                .get(idx + 1)
                .is_some_and(|next| is_mod_decl(next.trim_start()))
        {
            break;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let line_no = idx + 1;
        check_line(krate, rel, line_no, line, out);
    }
}

fn is_mod_decl(trimmed: &str) -> bool {
    trimmed.starts_with("mod ")
        || trimmed.starts_with("pub mod ")
        || trimmed.starts_with("pub(crate) mod ")
}

fn check_line(krate: &str, rel: &str, line_no: usize, line: &str, out: &mut Vec<Violation>) {
    if krate == "sorcar-core" && line.contains("Command::new(") {
        out.push(Violation::new(
            rel,
            format!("{rel}:{line_no}: Command::new( is forbidden in sorcar-core"),
        ));
        return;
    }
    if rel != GIT_RUNNER_REL && spawns_git_command(line) {
        out.push(Violation::new(
            rel,
            format!("{rel}:{line_no}: Command::new(\"git\") is only allowed in {GIT_RUNNER_REL}"),
        ));
    }
    if krate != "sorcar-git" && line.contains("git_command(") {
        out.push(Violation::new(
            rel,
            format!("{rel}:{line_no}: git_command( is forbidden outside crates/sorcar-git"),
        ));
    }
}

fn spawns_git_command(line: &str) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find("Command::new(") {
        let after = &rest[pos + "Command::new(".len()..];
        if after.trim_start().starts_with("\"git\"") {
            return true;
        }
        rest = after;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn qual_005_git_spawn_outside_runner_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-ui/src/bad.rs",
            "fn f() {\n    let _ = StdCommand::new(\"git\");\n}\n",
        );
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "crates/sorcar-ui/src/bad.rs");
        assert!(found[0].detail.contains("crates/sorcar-ui/src/bad.rs:2:"));
    }

    #[test]
    fn qual_005_runner_and_test_support_are_allowed() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-git/src/runner.rs",
            "fn f() { Command::new(\"git\"); }\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-git/src/test_repo.rs",
            "fn f() { Command::new(\"git\"); }\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-core/src/testing/mod.rs",
            "fn f() { Command::new(\"echo\"); }\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-core/src/tests_helper.rs",
            "fn f() { Command::new(\"echo\"); }\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-core/src/lib.rs",
            "pub fn ok() {}\n#[cfg(test)]\nmod tests {\n    fn t() { Command::new(\"git\"); }\n}\n",
        );
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn qual_005_any_command_in_core_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-core/src/proc.rs",
            "fn f() { std::process::Command::new(\"ls\"); }\n",
        );
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "crates/sorcar-core/src/proc.rs");
        assert!(
            found[0]
                .detail
                .contains("crates/sorcar-core/src/proc.rs:1:")
        );
    }

    #[test]
    fn qual_005_git_command_helper_outside_git_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-ui/src/listing.rs",
            "fn f() { let _ = sorcar_git::runner::git_command(); }\n",
        );
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "crates/sorcar-ui/src/listing.rs");
        assert!(
            found[0]
                .detail
                .contains("crates/sorcar-ui/src/listing.rs:1:")
        );
    }
}
