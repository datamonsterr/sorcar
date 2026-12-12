//! Regression coverage for Git hook variables and ambient config in temp repositories.

use std::fs;
use std::process::Command;

use crate::test_repo::{TestRepo, dunce};

/// Set only for the subprocess that exercises the hostile Git environment.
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
fn qual_041_test_repo_ignores_global_git_config_and_git_dir() {
    let victim = TestRepo::with_commit();
    let before = fingerprint(&victim);
    let global = victim.dir.path().join("global.gitconfig");
    let bad_config =
        "[user]\nname = Bogus Identity\nemail = bogus@example.com\n[qual041]\nambient = true\n";
    fs::write(&global, bad_config).expect("write bogus global Git config");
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
        .env("GIT_CONFIG_GLOBAL", &global)
        .env("GIT_AUTHOR_NAME", "Bogus Author")
        .env("GIT_AUTHOR_EMAIL", "bogus-author@example.com")
        .env("GIT_COMMITTER_NAME", "Bogus Committer")
        .env("GIT_COMMITTER_EMAIL", "bogus-committer@example.com")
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
    assert_eq!(
        fs::read_to_string(global).expect("global config"),
        bad_config
    );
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
    let identity = "Sorcar Test <test@sorcar.invalid> / Sorcar Test <test@sorcar.invalid>";
    let log = repo.git(&["log", "--format=%an <%ae> / %cn <%ce>"]);
    assert_eq!(log.lines().collect::<Vec<_>>(), [identity, identity]);
    let global = repo
        .runner()
        .output(["config", "--get", "qual041.ambient"])
        .expect("query Git config");
    assert_eq!(global.status.code(), Some(1), "{global:?}");
    let top = repo.git(&["rev-parse", "--show-toplevel"]);
    assert_eq!(dunce(std::path::Path::new(&top)), repo.path);
}
