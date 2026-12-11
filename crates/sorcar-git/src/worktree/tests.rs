use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use super::*;
use crate::test_repo::{TestRepo, dunce};
use crate::worktree_list::list_worktrees;

fn options(repo: &TestRepo, name: &str) -> CreateOptions {
    CreateOptions {
        name: name.into(),
        branch: None,
        base: None,
        default_base: None,
        branch_prefix: None,
        worktrees_dir: repo.dir.path().join("worktrees"),
    }
}

fn create_named(repo: &TestRepo, name: &str) -> CreatedWorktree {
    create(&repo.path, options(repo, name)).unwrap()
}

fn assert_registered(git: &Git, path: &Path) {
    assert!(
        list_worktrees(git)
            .unwrap()
            .iter()
            .any(|entry| { comparable_path(&entry.path) == comparable_path(path) }),
        "missing registration for {}",
        path.display()
    );
}

fn assert_removed(git: &Git, path: &Path) {
    assert!(!path.exists());
    assert!(
        !list_worktrees(git)
            .unwrap()
            .iter()
            .any(|entry| { comparable_path(&entry.path) == comparable_path(path) }),
        "stale registration for {}",
        path.display()
    );
}

fn checkout_head(path: &Path) -> String {
    Git::new(path).run_trimmed(["rev-parse", "HEAD"]).unwrap()
}

fn branch_exists(repo: &TestRepo, branch: &str) -> bool {
    create::ref_exists(&repo.runner(), &format!("refs/heads/{branch}")).unwrap()
}

#[test]
fn ws_002_creates_from_origin_main_without_tracking() {
    let repo = TestRepo::with_commit();
    let clone = repo.dir.path().join("clone");
    repo.runner()
        .run([
            OsStr::new("clone"),
            OsStr::new("--"),
            repo.path.as_os_str(),
            clone.as_os_str(),
        ])
        .unwrap();
    let cloned_git = Git::new(&clone);
    cloned_git
        .run([
            "-c",
            "user.name=Sorcar Test",
            "-c",
            "user.email=test@sorcar.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "different local main",
            "--allow-empty",
        ])
        .unwrap();
    let expected = cloned_git
        .run_trimmed(["rev-parse", "origin/main"])
        .unwrap();
    assert_ne!(checkout_head(&clone), expected);

    let mut options = options(&repo, "task-a");
    options.default_base = Some("origin/main".into());
    let created = create(&clone, options).unwrap();
    assert_eq!(created.branch, "task-a");
    assert_eq!(created.base_ref, "origin/main");
    assert_eq!(created.start_commit, expected);
    assert_eq!(checkout_head(&created.path), expected);
    assert_eq!(
        Git::new(&created.path)
            .run_trimmed(["symbolic-ref", "HEAD"])
            .unwrap(),
        "refs/heads/task-a"
    );
    assert!(
        cloned_git
            .run_trimmed(["for-each-ref", "--format=%(upstream)", "refs/heads/task-a",])
            .unwrap()
            .is_empty()
    );
    assert_registered(&cloned_git, &created.path);
}

#[test]
fn ws_002_prefers_the_supplied_base() {
    let repo = TestRepo::with_commit();
    repo.git(&["switch", "-c", "feature-x"]);
    repo.write("feature.txt", "feature\n");
    let expected = repo.commit_all("feature");
    repo.git(&["switch", "main"]);
    let mut options = options(&repo, "task-a");
    options.base = Some("feature-x".into());
    options.default_base = Some("main".into());

    let created = create(&repo.path, options).unwrap();
    assert_eq!(created.base_ref, "feature-x");
    assert_eq!(created.start_commit, expected);
    assert_eq!(checkout_head(&created.path), expected);
}

#[test]
fn ws_002_uses_an_explicit_branch_without_a_prefix() {
    let repo = TestRepo::with_commit();
    let mut options = options(&repo, "display name");
    options.branch = Some("DAT-111-fix".into());
    options.branch_prefix = Some("team/".into());
    let created = create(&repo.path, options).unwrap();

    assert_eq!(created.branch, "DAT-111-fix");
    assert!(branch_exists(&repo, "DAT-111-fix"));
    assert!(!branch_exists(&repo, "team/DAT-111-fix"));
}

#[test]
fn ws_002_prefixes_a_derived_branch() {
    let repo = TestRepo::with_commit();
    let mut options = options(&repo, "fix");
    options.branch_prefix = Some("team/".into());
    let created = create(&repo.path, options).unwrap();

    assert_eq!(created.branch, "team/fix");
    assert_eq!(created.path.file_name(), Some(OsStr::new("fix")));
}

#[test]
fn ws_005_suffixes_an_explicit_branch_checked_out_elsewhere() {
    let repo = TestRepo::with_commit();
    let original = create_named(&repo, "exact");
    let mut options = options(&repo, "display");
    options.branch = Some("exact".into());
    let created = create(&repo.path, options).unwrap();

    assert_eq!(created.branch, "exact-2");
    assert_eq!(created.path.file_name(), Some(OsStr::new("exact-2")));
    assert_registered(&repo.runner(), &original.path);
}

#[test]
fn ws_005_suffixes_until_both_names_are_free() {
    let repo = TestRepo::with_commit();
    repo.git(&["branch", "taken"]);
    let options = options(&repo, "taken");
    let occupied = options.worktrees_dir.join("taken-2");
    fs::create_dir_all(&occupied).unwrap();
    fs::write(occupied.join("keep.txt"), "keep\n").unwrap();
    let created = create(&repo.path, options).unwrap();

    assert_eq!(created.branch, "taken-3");
    assert_eq!(created.path.file_name(), Some(OsStr::new("taken-3")));
    assert_eq!(
        fs::read_to_string(occupied.join("keep.txt")).unwrap(),
        "keep\n"
    );
}

#[test]
fn ws_005_keeps_slashes_in_branches_and_flattens_folders() {
    let repo = TestRepo::with_commit();
    let mut options = options(&repo, "display");
    options.branch = Some("a/b".into());
    let first = create(&repo.path, options.clone()).unwrap();
    let second = create(&repo.path, options).unwrap();

    assert_eq!(first.branch, "a/b");
    assert_eq!(first.path.file_name(), Some(OsStr::new("a-b")));
    assert_eq!(second.branch, "a/b-2");
    assert_eq!(second.path.file_name(), Some(OsStr::new("a-b-2")));
}

#[test]
fn ws_006_refuses_reuse_and_names_the_checkout_for_both_case_aliases() {
    let repo = TestRepo::with_commit();
    repo.git(&["config", "core.ignoreCase", "true"]);
    let existing = create_named(&repo, "feat");
    let list = list_worktrees(&repo.runner()).unwrap();
    let registered_path = &list
        .iter()
        .find(|entry| entry.branch() == Some("feat"))
        .unwrap()
        .path;
    assert_eq!(dunce(&existing.path), dunce(registered_path));

    for branch in ["feat", "Feat"] {
        let mut options = options(&repo, "reuse");
        options.branch = Some(branch.into());
        let error = create_reusing_branch(&repo.path, options).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Conflict);
        assert!(
            error
                .to_string()
                .contains(&*registered_path.to_string_lossy())
        );
    }
    assert_eq!(list_worktrees(&repo.runner()).unwrap(), list);
}

fn install_failing_checkout_hook(repo: &TestRepo) {
    let hooks = repo.path.join(".git").join("hooks");
    let hook = hooks.join("post-checkout");
    fs::write(&hook, "#!/bin/sh\nexit 42\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.runner()
        .run([
            OsStr::new("config"),
            OsStr::new("core.hooksPath"),
            hooks.as_os_str(),
        ])
        .unwrap();
}

#[test]
fn ws_007_rolls_back_a_failed_post_checkout_hook() {
    let repo = TestRepo::with_commit();
    install_failing_checkout_hook(&repo);
    let options = options(&repo, "failed");
    let path = options.worktrees_dir.join("failed");
    let error = create(&repo.path, options).unwrap_err();

    assert!(error.to_string().contains("42"), "{error}");
    assert!(!branch_exists(&repo, "failed"));
    assert_removed(&repo.runner(), &path);
}

#[test]
fn ws_007_rolls_back_the_branch_when_git_cleans_up_a_failed_checkout() {
    let repo = TestRepo::with_commit();
    repo.write(".gitattributes", "README.md filter=sorcar-test\n");
    repo.commit_all("add checkout filter");
    repo.git(&["config", "filter.sorcar-test.smudge", "exit 23"]);
    repo.git(&["config", "filter.sorcar-test.required", "true"]);
    let options = options(&repo, "smudge-failure");
    let path = options.worktrees_dir.join("smudge-failure");

    let error = create(&repo.path, options).unwrap_err();
    assert!(error.to_string().contains("smudge filter"), "{error}");
    assert!(!branch_exists(&repo, "smudge-failure"));
    assert_removed(&repo.runner(), &path);
}

#[test]
fn ws_007_preserves_a_preexisting_directory_when_add_fails() {
    let repo = TestRepo::with_commit();
    install_failing_checkout_hook(&repo);
    let options = options(&repo, "occupied");
    let original = options.worktrees_dir.join("occupied");
    fs::create_dir_all(&original).unwrap();
    fs::write(original.join("keep.txt"), "existing\n").unwrap();
    let candidate_path = options.worktrees_dir.join("occupied-2");

    create(&repo.path, options).unwrap_err();
    assert_eq!(
        fs::read_to_string(original.join("keep.txt")).unwrap(),
        "existing\n"
    );
    assert_eq!(fs::read_dir(&original).unwrap().count(), 1);
    assert!(!branch_exists(&repo, "occupied-2"));
    assert_removed(&repo.runner(), &candidate_path);
}

#[test]
fn ws_007_reclaims_only_the_stale_target_registration() {
    let repo = TestRepo::with_commit();
    let mut old = options(&repo, "slot");
    old.branch_prefix = Some("old".into());
    let old = create(&repo.path, old).unwrap();
    let sibling = create_named(&repo, "sibling");
    fs::remove_dir_all(&old.path).unwrap();
    fs::remove_dir_all(&sibling.path).unwrap();

    let fresh = create_named(&repo, "slot");
    assert_eq!(dunce(&fresh.path), dunce(&old.path));
    assert_eq!(fresh.branch, "slot");
    assert_registered(&repo.runner(), &sibling.path);
    assert!(branch_exists(&repo, "old/slot"));
}

#[test]
fn ws_007_keeps_a_locked_missing_registration() {
    let repo = TestRepo::with_commit();
    let mut old = options(&repo, "slot");
    old.branch_prefix = Some("old".into());
    let old = create(&repo.path, old).unwrap();
    repo.runner()
        .run([
            OsStr::new("worktree"),
            OsStr::new("lock"),
            old.path.as_os_str(),
        ])
        .unwrap();
    fs::remove_dir_all(&old.path).unwrap();

    let error = create(&repo.path, options(&repo, "slot")).unwrap_err();
    assert!(error.to_string().contains("locked"));
    assert_registered(&repo.runner(), &old.path);
    assert!(!branch_exists(&repo, "slot"));
}

#[test]
fn ws_008_failed_default_lookup_suggests_an_explicit_base() {
    let repo = TestRepo::with_commit();
    repo.git(&["branch", "-m", "main", "custom"]);
    let error = create(&repo.path, options(&repo, "work"))
        .unwrap_err()
        .to_string();

    assert!(error.contains("Could not look up the default base branch"));
    assert!(error.contains("--base-branch"));
    assert_eq!(list_worktrees(&repo.runner()).unwrap().len(), 1);
}

#[test]
fn ws_008_follows_origin_head_before_other_default_candidates() {
    let repo = TestRepo::with_commit();
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/trunk",
    ]);
    assert_eq!(
        default_base_ref(&repo.runner()).unwrap().as_deref(),
        Some("origin/trunk")
    );
}

#[test]
fn ws_013_lists_dirty_unicode_paths_and_force_removes_the_checkout() {
    let repo = TestRepo::with_commit();
    repo.git(&["config", "core.quotepath", "true"]);
    let worktree = create_named(&repo, "dirty");
    fs::write(worktree.path.join("é.txt"), "work in progress\n").unwrap();

    let error = remove(&repo.path, &worktree.path, RemoveOptions::default()).unwrap_err();
    assert_eq!(error.code(), ErrorCode::Conflict);
    assert!(error.to_string().contains("é.txt"), "{error}");
    assert_registered(&repo.runner(), &worktree.path);
    remove(
        &repo.path,
        &worktree.path,
        RemoveOptions {
            force: true,
            ..RemoveOptions::default()
        },
    )
    .unwrap();
    assert_removed(&repo.runner(), &worktree.path);
    assert!(branch_exists(&repo, "dirty"));
}

#[test]
fn ws_013_refuses_removing_the_main_worktree_even_with_force() {
    let repo = TestRepo::with_commit();
    let error = remove(
        &repo.path,
        &repo.path,
        RemoveOptions {
            force: true,
            ..RemoveOptions::default()
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Conflict);
    assert!(error.to_string().contains("main worktree"));
    assert_registered(&repo.runner(), &repo.path);
}

#[test]
fn ws_013_refuses_removing_a_worktree_containing_a_registered_checkout() {
    let repo = TestRepo::with_commit();
    let outer = create_named(&repo, "outer");
    let mut child = options(&repo, "inner");
    child.worktrees_dir = outer.path.clone();
    let inner = create(&repo.path, child).unwrap();

    let error = remove(
        &repo.path,
        &outer.path,
        RemoveOptions {
            force: true,
            ..RemoveOptions::default()
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Conflict);
    assert!(
        error
            .to_string()
            .contains("contains another registered worktree")
    );
    assert_registered(&repo.runner(), &outer.path);
    assert_registered(&repo.runner(), &inner.path);
}

fn delete_options(base: &str) -> RemoveOptions {
    RemoveOptions {
        delete_branch: true,
        base_branch: Some(base.into()),
        ..RemoveOptions::default()
    }
}

fn commit_in(path: &Path, message: &str) -> String {
    let git = Git::new(path);
    git.run(["commit", "-qm", message, "--allow-empty"])
        .unwrap();
    checkout_head(path)
}

#[test]
fn ws_014_deletes_a_branch_merged_into_the_base_but_not_head() {
    let repo = TestRepo::with_commit();
    let worktree = create_named(&repo, "feature");
    let feature = commit_in(&worktree.path, "feature");
    repo.git(&["branch", "base", &feature]);
    assert_ne!(checkout_head(&repo.path), feature);

    let report = remove(&repo.path, &worktree.path, delete_options("base")).unwrap();
    assert_eq!(report.deleted_branch.as_deref(), Some("feature"));
    assert!(report.warnings.is_empty());
    assert!(!branch_exists(&repo, "feature"));
    assert_removed(&repo.runner(), &worktree.path);
}

#[test]
fn ws_014_preserves_a_branch_merged_into_head_but_not_the_base() {
    let repo = TestRepo::with_commit();
    let worktree = create_named(&repo, "feature");
    let feature = commit_in(&worktree.path, "feature");
    repo.git(&["branch", "base", "main"]);
    repo.git(&["merge", "--ff-only", "feature"]);
    assert_eq!(checkout_head(&repo.path), feature);

    let report = remove(&repo.path, &worktree.path, delete_options("base")).unwrap();
    assert_eq!(report.warnings, ["local branch \"feature\" was kept"]);
    assert_eq!(report.deleted_branch, None);
    assert_eq!(repo.git(&["rev-parse", "feature"]), feature);
    assert_removed(&repo.runner(), &worktree.path);
}

fn detach(repo: &TestRepo) -> CreatedWorktree {
    let worktree = create_named(repo, "scratch");
    Git::new(&worktree.path)
        .run(["switch", "--detach"])
        .unwrap();
    worktree
}

#[test]
fn ws_014_saves_unreferenced_detached_commits_on_a_scratch_branch() {
    let repo = TestRepo::with_commit();
    let worktree = detach(&repo);
    let head = commit_in(&worktree.path, "detached");
    let expected = format!("detached-scratch-{}", &head[..7]);

    let report = remove(&repo.path, &worktree.path, RemoveOptions::default()).unwrap();
    assert_eq!(report.scratch_branch.as_deref(), Some(expected.as_str()));
    assert_eq!(repo.git(&["rev-parse", &expected]), head);
    assert_removed(&repo.runner(), &worktree.path);
}

#[test]
fn ws_014_creates_no_scratch_branch_when_a_tag_holds_the_commit() {
    let repo = TestRepo::with_commit();
    let worktree = detach(&repo);
    let head = commit_in(&worktree.path, "detached");
    repo.git(&["tag", "keeper", &head]);

    let report = remove(&repo.path, &worktree.path, RemoveOptions::default()).unwrap();
    assert_eq!(report.scratch_branch, None);
    assert_removed(&repo.runner(), &worktree.path);
}

#[test]
fn ws_014_preserves_an_explicit_base_branch() {
    let repo = TestRepo::with_commit();
    let worktree = create_named(&repo, "base");
    let report = remove(
        &repo.path,
        &worktree.path,
        delete_options("refs/heads/base"),
    )
    .unwrap();

    assert_eq!(report.deleted_branch, None);
    assert!(branch_exists(&repo, "base"));
    assert_removed(&repo.runner(), &worktree.path);
}

#[test]
fn ws_014_preserves_the_remote_default_branch_even_with_an_explicit_base() {
    let repo = TestRepo::with_commit();
    let worktree = create_named(&repo, "trunk");
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/trunk",
    ]);
    let report = remove(&repo.path, &worktree.path, delete_options("main")).unwrap();

    assert_eq!(report.deleted_branch, None);
    assert!(branch_exists(&repo, "trunk"));
    assert_removed(&repo.runner(), &worktree.path);
}

#[test]
fn ws_016_removes_only_the_missing_registration_and_allows_branch_reuse() {
    let repo = TestRepo::with_commit();
    let first = create_named(&repo, "missing");
    let sibling = create_named(&repo, "sibling");
    fs::remove_dir_all(&first.path).unwrap();
    fs::remove_dir_all(&sibling.path).unwrap();

    let missing = list_worktrees(&repo.runner())
        .unwrap()
        .into_iter()
        .find(|entry| entry.branch() == Some("missing"))
        .unwrap();
    assert!(missing.prunable);
    let report = remove(&repo.path, &first.path, delete_options("main")).unwrap();
    assert_eq!(report, RemoveReport::default());
    assert_removed(&repo.runner(), &first.path);
    assert_registered(&repo.runner(), &sibling.path);
    let reused = create_reusing_branch(&repo.path, options(&repo, "missing")).unwrap();
    assert_eq!(reused.branch, "missing");
    assert_eq!(reused.start_commit, first.start_commit);
    assert_registered(&repo.runner(), &reused.path);
}
