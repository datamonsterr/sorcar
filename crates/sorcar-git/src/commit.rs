//! Commit staged changes (GIT-007).

use serde::{Deserialize, Serialize};
use sorcar_core::error::Result;
use sorcar_core::{CoreError, ErrorCode};

use crate::Git;

/// The commit created from the staged changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    /// Full object ID of the new commit.
    pub sha: String,
    /// Subject as recorded by Git, including any changes made by commit hooks.
    pub subject: String,
}

/// Commits staged changes with the supplied message and runs configured Git hooks.
pub fn commit(git: &Git, message: &str) -> Result<CommitResult> {
    if message.trim().is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "Commit message cannot be empty",
        ));
    }
    git.run_with_stdin(["commit", "-F", "-"], message.as_bytes())?;
    let info = git.run([
        "log",
        "-1",
        "--no-notes",
        "--no-show-signature",
        "--format=%H%x00%s",
        "HEAD",
        "--",
    ])?;
    let (sha, subject) = info
        .strip_suffix('\n')
        .unwrap_or(&info)
        .split_once('\0')
        .ok_or_else(|| CoreError::new(ErrorCode::Git, "Could not read the new commit"))?;
    Ok(CommitResult {
        sha: sha.into(),
        subject: subject.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::stage;
    use crate::test_repo::TestRepo;

    fn pre_commit_hook(repo: &TestRepo, script: &str) {
        repo.git(&["config", "core.hooksPath", ".git/hooks"]);
        repo.write(".git/hooks/pre-commit", script);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let path = repo.path.join(".git").join("hooks").join("pre-commit");
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn git_007_commits_staged_changes_and_runs_hook() {
        let repo = TestRepo::with_commit();
        pre_commit_hook(&repo, "#!/bin/sh\ntouch .git/pre-commit-ran\n");
        repo.write("README.md", "edited\n");
        stage(&repo.runner(), &["README.md"]).unwrap();

        let subject = "test: golden daily loop";
        let result = commit(&repo.runner(), &format!("{subject}\n\nCommit body")).unwrap();

        assert_eq!(result.sha, repo.git(&["rev-parse", "HEAD"]));
        assert_eq!(result.subject, subject);
        assert_eq!(repo.git(&["show", "-s", "--format=%s", "HEAD"]), subject);
        assert_eq!(
            repo.git(&["show", "-s", "--format=%an <%ae>", "HEAD"]),
            "Sorcar Test <test@sorcar.invalid>"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
        assert!(repo.path.join(".git").join("pre-commit-ran").is_file());
    }

    #[test]
    fn git_007_rejects_empty_message_before_invoking_git() {
        let repo = TestRepo::with_commit();
        let absent_cwd = Git::new(repo.path.join("missing"));
        for message in ["", " \t\r\n", "\u{2003}"] {
            let error = commit(&absent_cwd, message).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidArgument);
        }
    }

    #[test]
    fn git_007_preserves_index_when_pre_commit_hook_fails() {
        let repo = TestRepo::with_commit();
        let old_head = repo.git(&["rev-parse", "HEAD"]);
        pre_commit_hook(&repo, "#!/bin/sh\necho 'lint failed' >&2\nexit 1\n");
        repo.write("README.md", "to commit\n");
        stage(&repo.runner(), &["README.md"]).unwrap();
        let before = repo.git(&["ls-files", "--stage", "-z"]);

        let error = commit(&repo.runner(), "blocked commit").unwrap_err();

        assert_eq!(error.code(), ErrorCode::Git);
        assert!(error.to_string().contains("lint failed"), "{error}");
        // Git may refresh cached metadata even when the hook rejects the commit.
        assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), before);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), old_head);
        assert_eq!(repo.git(&["status", "--porcelain"]), "M  README.md");
    }
}
