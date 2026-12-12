//! Branch ref labels and upstream status (GIT-008).
use crate::Git;
use serde::Serialize;

/// Short label for local and remote tracking refs; other namespaces keep their full name.
pub fn branch_ref_label(r: &str) -> String {
    r.strip_prefix("refs/heads/")
        .or_else(|| r.strip_prefix("refs/remotes/"))
        .unwrap_or(r)
        .to_owned()
}
/// Build unique labels for a collection of refs, preserving full refs on collisions.
pub fn branch_ref_labels(refs: &[&str]) -> Vec<String> {
    refs.iter()
        .map(|r| {
            let label = branch_ref_label(r);
            let count = refs
                .iter()
                .filter(|other| branch_ref_label(other) == label)
                .count();
            if label.starts_with("refs/") || count > 1 {
                (*r).to_owned()
            } else {
                label
            }
        })
        .collect()
}
/// Current branch/upstream information and commit counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchStatus {
    /// Current local branch ref.
    pub branch: Option<String>,
    /// Effective upstream ref.
    pub upstream: Option<String>,
    /// Commits ahead of upstream.
    pub ahead: usize,
    /// Commits behind upstream.
    pub behind: usize,
}
/// Read branch status and fallback to origin/<branch> when no configured upstream exists.
pub fn read_branch_status(git: &Git) -> Result<BranchStatus, crate::runner::GitError> {
    let branch = git
        .run(["branch", "--show-current"])
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let configured = git
        .run([
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ])
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let effective = configured.or_else(|| {
        branch.as_ref().and_then(|b| {
            let candidate = format!("origin/{b}");
            git.run([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/{candidate}"),
            ])
            .ok()
            .map(|_| candidate)
        })
    });
    let (ahead, behind) = if let Some(up) = &effective {
        let query = format!("HEAD...{up}");
        let counts = git.run_trimmed(["rev-list", "--left-right", "--count", query.as_str()])?;
        let mut i = counts
            .split_whitespace()
            .filter_map(|s| s.parse::<usize>().ok());
        (i.next().unwrap_or(0), i.next().unwrap_or(0))
    } else {
        (0, 0)
    };
    Ok(BranchStatus {
        branch: branch.map(|b| format!("refs/heads/{b}")),
        upstream: effective,
        ahead,
        behind,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_repo::TestRepo;
    #[test]
    fn git_008_labels_branch_refs() {
        assert_eq!(branch_ref_label("refs/heads/main"), "main");
        assert_eq!(
            branch_ref_label("refs/remotes/origin/feature"),
            "origin/feature"
        );
        assert_eq!(branch_ref_label("refs/tags/v1"), "refs/tags/v1");
    }
    #[test]
    fn git_008_reads_current_branch_without_upstream() {
        let r = TestRepo::with_commit();
        let s = read_branch_status(&r.runner()).expect("branch status");
        assert_eq!(s.branch.as_deref(), Some("refs/heads/main"));
        assert_eq!(s.ahead, 0);
    }

    #[test]
    fn git_008_reads_ahead_behind_from_real_clone() {
        let origin = TestRepo::with_commit();
        let clone_dir = tempfile::tempdir().expect("clone dir");
        let clone_path = clone_dir.path().join("clone");
        Git::new(clone_dir.path())
            .run([
                "clone",
                "--quiet",
                origin.path.to_str().expect("path"),
                clone_path.to_str().expect("clone path"),
            ])
            .expect("clone");
        let local = Git::new(&clone_path);
        local.run(["config", "user.name", "Test"]).expect("config");
        local
            .run(["config", "user.email", "test@example.invalid"])
            .expect("config");
        std::fs::write(clone_path.join("local"), "local\n").expect("write");
        local.run(["add", "local"]).expect("add");
        local.run(["commit", "-qm", "local"]).expect("commit");
        origin.write("remote", "remote\n");
        origin.commit_all("remote");
        local.run(["fetch", "origin"]).expect("fetch");
        local
            .run(["branch", "--set-upstream-to=origin/main"])
            .expect("upstream");
        let status = read_branch_status(&local).expect("status");
        assert_eq!((status.ahead, status.behind), (1, 1));
    }

    #[test]
    fn git_008_uses_origin_branch_without_configured_upstream() {
        let origin = TestRepo::with_commit();
        let outer = tempfile::tempdir().expect("parent");
        let path = outer.path().join("checkout");
        Git::new(outer.path())
            .run([
                "clone",
                "--quiet",
                "--no-single-branch",
                origin.path.to_str().expect("origin"),
                path.to_str().expect("checkout"),
            ])
            .expect("clone");
        let git = Git::new(&path);
        git.run(["config", "user.name", "Test"]).expect("config");
        git.run(["config", "user.email", "test@example.invalid"])
            .expect("config");
        git.run(["checkout", "-qb", "feature"]).expect("branch");
        std::fs::write(path.join("feature"), "feature\n").expect("write");
        git.run(["add", "feature"]).expect("add");
        git.run(["commit", "-qm", "feature"]).expect("commit");
        git.run(["push", "origin", "feature"])
            .expect("push without -u");
        git.run(["fetch", "origin"]).expect("fetch");
        let status = read_branch_status(&git).expect("status");
        assert_eq!(status.upstream.as_deref(), Some("origin/feature"));
        assert_eq!(status.ahead, 0);
    }

    #[test]
    fn git_008_labels_are_unique_on_ref_collision() {
        let refs = [
            "refs/heads/origin/main",
            "refs/heads/refs/heads/origin/main",
            "refs/remotes/origin/main",
        ];
        let labels = branch_ref_labels(&refs);
        assert_eq!(
            labels
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            refs.len()
        );
    }
}
