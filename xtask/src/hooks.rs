//! `cargo xtask install-hooks`: points git at the tracked `.githooks/` directory.

use std::path::Path;
use std::process::Command;

/// Directory holding the tracked hooks, relative to the workspace root.
pub const HOOKS_DIR: &str = ".githooks";

/// Sets `core.hooksPath` so `.githooks/pre-push` runs the gate before every push.
pub fn install(root: &Path) -> Result<(), String> {
    let hook = root.join(HOOKS_DIR).join("pre-push");
    if !hook.is_file() {
        return Err(format!("missing {}", hook.display()));
    }
    let status = Command::new("git")
        .args(["config", "core.hooksPath", HOOKS_DIR])
        .current_dir(root)
        .status()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !status.success() {
        return Err(format!(
            "`git config core.hooksPath {HOOKS_DIR}` failed ({status})"
        ));
    }
    println!("installed git hooks: core.hooksPath = {HOOKS_DIR}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
    }

    #[test]
    fn pre_push_hook_runs_the_gate() {
        let hook = std::fs::read_to_string(repo_root().join(HOOKS_DIR).join("pre-push")).unwrap();
        assert!(hook.starts_with("#!/bin/sh"));
        assert!(hook.contains("cargo xtask ci"));
    }

    #[test]
    fn install_sets_hooks_path_in_a_fresh_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status();
        assert!(ok.unwrap().success());
        std::fs::create_dir_all(dir.path().join(HOOKS_DIR)).unwrap();
        std::fs::write(dir.path().join(HOOKS_DIR).join("pre-push"), "#!/bin/sh\n").unwrap();
        install(dir.path()).unwrap();
        let out = Command::new("git")
            .args(["config", "core.hooksPath"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), HOOKS_DIR);
    }

    #[test]
    fn install_fails_without_the_hook() {
        let dir = tempfile::tempdir().unwrap();
        assert!(install(dir.path()).is_err());
    }
}
