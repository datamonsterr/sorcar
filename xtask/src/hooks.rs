//! `cargo xtask install-hooks`: points git at the tracked `.githooks/` directory.
//!
//! `pre-push` runs the gate; `commit-msg` runs `commit-lint`; `post-merge` and `post-checkout`
//! start `clean-builds`.

use std::path::Path;

/// Directory holding the tracked hooks, relative to the workspace root.
pub(crate) const HOOKS_DIR: &str = ".githooks";

/// The hooks `install` requires.
pub(crate) const HOOKS: [&str; 4] = ["pre-push", "commit-msg", "post-merge", "post-checkout"];

/// Sets `core.hooksPath` so every hook in [`HOOKS`] runs, in this and every other worktree.
pub(crate) fn install(root: &Path) -> Result<(), String> {
    for name in HOOKS {
        let hook = root.join(HOOKS_DIR).join(name);
        if !hook.is_file() {
            return Err(format!("missing {}", hook.display()));
        }
    }
    let status = crate::util::command("git")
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
    fn qual_060_commit_msg_hook_runs_commit_lint() {
        let hook = std::fs::read_to_string(repo_root().join(HOOKS_DIR).join("commit-msg")).unwrap();
        assert!(hook.starts_with("#!/bin/sh"));
        assert!(hook.contains("cargo xtask commit-lint \"$1\""));
        assert!(HOOKS.contains(&"commit-msg"));
    }

    #[test]
    fn merge_and_checkout_hooks_start_the_cleanup_without_failing_git() {
        let merge =
            std::fs::read_to_string(repo_root().join(HOOKS_DIR).join("post-merge")).unwrap();
        assert!(merge.starts_with("#!/bin/sh"));
        assert!(merge.contains("sorcar-clean-builds.service"));
        assert!(merge.contains("cargo xtask clean-builds"));
        assert!(merge.trim_end().ends_with("exit 0"));
        let checkout =
            std::fs::read_to_string(repo_root().join(HOOKS_DIR).join("post-checkout")).unwrap();
        assert!(checkout.contains("post-merge"));
    }

    #[test]
    fn install_sets_hooks_path_in_a_fresh_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ok = crate::util::command("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status();
        assert!(ok.unwrap().success());
        std::fs::create_dir_all(dir.path().join(HOOKS_DIR)).unwrap();
        for name in HOOKS {
            std::fs::write(dir.path().join(HOOKS_DIR).join(name), "#!/bin/sh\n").unwrap();
        }
        install(dir.path()).unwrap();
        let out = crate::util::command("git")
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
        std::fs::create_dir_all(dir.path().join(HOOKS_DIR)).unwrap();
        std::fs::write(dir.path().join(HOOKS_DIR).join("pre-push"), "#!/bin/sh\n").unwrap();
        assert!(
            install(dir.path()).is_err(),
            "commit-msg, post-merge and post-checkout are required"
        );
    }
}
