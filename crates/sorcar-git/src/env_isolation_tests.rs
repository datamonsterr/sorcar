//! Regression: a temp-repo helper run with `GIT_DIR` aimed at another repository (as git does
//! for hooks, e.g. the pre-push gate) must leave that repository untouched.

use std::process::Command;

use crate::test_repo::{TestRepo, dunce};

/// Set only in the child run that [`temp_repo_helper_ignores_inherited_git_dir`] starts.
const CHILD_FLAG: &str = "SORCAR_GIT_ENV_ISOLATION_CHILD";

/// Snapshot of what the incident changed: refs, commit count and local config.
fn fingerprint(repo: &TestRepo) -> (String, String, String) {
    (
        repo.git(&["for-each-ref", "--format=%(refname) %(objectname)"]),
        repo.git(&["rev-list", "--all", "--count"]),
        repo.git(&["config", "--local", "--list"]),
    )
}

#[test]
fn temp_repo_helper_ignores_inherited_git_dir() {
    let victim = TestRepo::with_commit();
    let before = fingerprint(&victim);
    let exe = std::env::current_exe().expect("test binary");
    // Re-run this test binary (only the child test below) with the variables git exports to
    // hooks pointing at `victim`. The parent cannot set them on itself (no unsafe code).
    let out = Command::new(exe)
        .args([
            "--exact",
            "env_isolation_tests::child_builds_a_temp_repo",
            "--nocapture",
        ])
        .env(CHILD_FLAG, "1")
        .env("GIT_DIR", victim.path.join(".git"))
        .env("GIT_WORK_TREE", &victim.path)
        .env("GIT_INDEX_FILE", victim.path.join(".git").join("index"))
        .output()
        .expect("run child test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "child failed: {stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("1 passed"),
        "child test did not run: {stdout}"
    );
    assert_eq!(fingerprint(&victim), before, "the outer repository changed");
}

/// Runs only as the child of the test above; a no-op in a normal test run.
#[test]
fn child_builds_a_temp_repo() {
    if std::env::var_os(CHILD_FLAG).is_none() {
        return;
    }
    let repo = TestRepo::with_commit();
    repo.write("a.txt", "a\n");
    repo.git(&["add", "a.txt"]);
    repo.git(&["commit", "-q", "-m", "second"]);
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "2");
    let top = repo.git(&["rev-parse", "--show-toplevel"]);
    assert_eq!(dunce(std::path::Path::new(&top)), repo.path);
}
