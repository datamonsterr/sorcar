//! The crates changed since the merge base with `origin/main`, for `cargo xtask ci --fast`.

use std::collections::BTreeSet;
use std::path::Path;

use crate::util;

/// Files outside any crate that change how every crate builds or tests.
const GLOBAL_FILES: [&str; 6] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "clippy.toml",
    ".config/nextest.toml",
    ".cargo/config.toml",
];

/// Workspace package names whose files changed (committed, staged, unstaged or untracked)
/// since the merge base. `None` means test everything: a global file changed or there is no
/// merge base to compare with.
pub(crate) fn crates(root: &Path) -> Result<Option<Vec<String>>, String> {
    let Some(base) = merge_base(root) else {
        eprintln!("test: no merge base with origin/main or main; testing every crate");
        return Ok(None);
    };
    let mut files = git_lines(root, &["diff", "--name-only", &base])?;
    files.extend(git_lines(
        root,
        &["ls-files", "--others", "--exclude-standard"],
    )?);
    let packages = workspace_packages(root)?;
    Ok(affected(&files, &packages))
}

/// Workspace packages whose files differ from the first parent of a GitHub PR merge ref.
/// `None` means a global file changed, so test everything.
pub(crate) fn crates_since_first_parent(root: &Path) -> Result<Option<Vec<String>>, String> {
    let files = git_lines(root, &["diff", "--name-only", "HEAD^1", "HEAD"])?;
    let files = if files.is_empty() {
        git_lines(root, &["ls-files", "--others", "--exclude-standard"])?
    } else {
        files
    };
    let packages = workspace_packages(root)?;
    Ok(affected(&files, &packages))
}

/// Maps changed paths to packages. `packages` holds (name, directory relative to the root,
/// with `/` separators; empty for a package at the root).
pub(crate) fn affected(files: &[String], packages: &[(String, String)]) -> Option<Vec<String>> {
    let mut out = BTreeSet::new();
    for file in files {
        if GLOBAL_FILES.contains(&file.as_str()) {
            return None;
        }
        let owner = packages
            .iter()
            .filter(|(_, dir)| !dir.is_empty() && file.starts_with(&format!("{dir}/")))
            .max_by_key(|(_, dir)| dir.len());
        if let Some((name, _)) = owner {
            out.insert(name.clone());
        }
    }
    Some(out.into_iter().collect())
}

fn merge_base(root: &Path) -> Option<String> {
    ["origin/main", "main"].iter().find_map(|base| {
        let out = util::command("git")
            .args(["merge-base", "HEAD", base])
            .current_dir(root)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    })
}

fn git_lines(root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    let out = util::command("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

fn workspace_packages(root: &Path) -> Result<Vec<(String, String)>, String> {
    let json = util::cargo_output(root, &["metadata", "--format-version", "1", "--no-deps"])?;
    let meta: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("bad cargo metadata: {e}"))?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let packages = meta["packages"].as_array().cloned().unwrap_or_default();
    Ok(packages
        .iter()
        .filter_map(|p| {
            let name = p["name"].as_str()?.to_string();
            let manifest = Path::new(p["manifest_path"].as_str()?);
            let dir = manifest.parent()?;
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
            let rel = dir.strip_prefix(&root).ok()?;
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            Some((name, rel))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkgs() -> Vec<(String, String)> {
        [
            ("sorcar-git", "crates/sorcar-git"),
            ("sorcar-gitx", "crates/sorcar-gitx"),
            ("xtask", "xtask"),
        ]
        .iter()
        .map(|(n, d)| (n.to_string(), d.to_string()))
        .collect()
    }

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn qual_051_fast_tests_only_changed_crates() {
        let got = affected(
            &files(&[
                "crates/sorcar-gitx/src/lib.rs",
                "xtask/src/ci.rs",
                "docs/adr/0001-foundations.md",
                "features/git.toml",
            ]),
            &pkgs(),
        );
        assert_eq!(
            got,
            Some(vec!["sorcar-gitx".to_string(), "xtask".to_string()])
        );
        assert_eq!(affected(&files(&["README.md"]), &pkgs()), Some(vec![]));
    }

    #[test]
    fn qual_051_fast_tests_everything_when_a_global_file_changes() {
        assert_eq!(affected(&files(&["Cargo.lock"]), &pkgs()), None);
        assert_eq!(affected(&files(&[".config/nextest.toml"]), &pkgs()), None);
    }

    #[test]
    fn qual_053_draft_selector_uses_first_parent_diff() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let out = util::command("git")
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "ci@example.invalid"]);
        git(&["config", "user.name", "CI"]);
        std::fs::create_dir_all(root.join("crates/example/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/example\"]\n",
        )
        .unwrap();
        std::fs::write(
            root.join("crates/example/Cargo.toml"),
            "[package]\nname=\"example\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        )
        .unwrap();
        std::fs::write(root.join("crates/example/src/lib.rs"), "pub fn base() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        let parent = util::command("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(root)
            .output()
            .unwrap();
        std::fs::write(
            root.join("crates/example/src/lib.rs"),
            "pub fn changed() {}\n",
        )
        .unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "pr head"]);
        let head = util::command("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(root)
            .output()
            .unwrap();
        git(&[
            "checkout",
            "-q",
            "--detach",
            String::from_utf8_lossy(&parent.stdout).trim(),
        ]);
        git(&[
            "merge",
            "-q",
            "--no-ff",
            String::from_utf8_lossy(&head.stdout).trim(),
            "-m",
            "merge ref",
        ]);
        assert_eq!(
            crates_since_first_parent(root).unwrap(),
            Some(vec!["example".to_string()])
        );
    }
}
