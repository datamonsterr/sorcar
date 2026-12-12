use super::*;

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod test_cases {
    use super::*;
    use crate::model::files::TreeWatcher;
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    struct Repo {
        _dir: tempfile::TempDir,
        path: std::path::PathBuf,
    }

    impl Repo {
        fn new() -> Self {
            let dir = tempdir().unwrap();
            let path = dir.path().join("repo");
            std::fs::create_dir(&path).unwrap();
            git(&path, &["init", "-q", "-b", "main"]);
            git(
                &path,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "config",
                    "core.autocrlf",
                    "false",
                ],
            );
            git(
                &path,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "config",
                    "user.name",
                    "t",
                ],
            );
            git(
                &path,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "config",
                    "user.email",
                    "t@t",
                ],
            );
            std::fs::write(path.join("base.txt"), "base\n").unwrap();
            git(&path, &["add", "base.txt"]);
            git(
                &path,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-qm",
                    "base",
                ],
            );
            Self { _dir: dir, path }
        }

        fn ops(&self) -> CliGitOps {
            CliGitOps::new(Git::new(&self.path))
        }

        fn status(&self) -> GitStatus {
            read_status(&Git::new(&self.path), 0).unwrap()
        }
    }

    fn git(path: &Path, args: &[&str]) -> String {
        let output = sorcar_git::test_repo::hermetic_git()
            .current_dir(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    fn git_005_ui_stage_and_unstage_rows_refresh_sections() {
        let repo = Repo::new();
        std::fs::write(repo.path.join("change.txt"), "new\n").unwrap();
        let mut controller = SourceControlController::new(repo.status(), Arc::new(repo.ops()));
        assert!(
            controller
                .model
                .rows
                .iter()
                .any(|row| row.path == "change.txt" && row.section == ChangeSection::Changes)
        );
        controller.stage_row("change.txt").unwrap();
        assert!(
            controller
                .model
                .rows
                .iter()
                .any(|row| row.path == "change.txt" && row.section == ChangeSection::Staged)
        );
        controller.unstage_row("change.txt").unwrap();
        assert!(
            controller
                .model
                .rows
                .iter()
                .any(|row| row.path == "change.txt" && row.section == ChangeSection::Changes)
        );
        assert!(repo.path.join("change.txt").is_file());
    }

    #[test]
    fn git_007_ui_commit_clears_message_and_refreshes_clean_status() {
        let repo = Repo::new();
        std::fs::write(repo.path.join("change.txt"), "new\n").unwrap();
        let mut controller = SourceControlController::new(repo.status(), Arc::new(repo.ops()));
        controller.stage_all().unwrap();
        controller.model.commit_message = "ui commit".to_owned();
        assert!(controller.model.can_commit());
        let result = controller.commit().unwrap();
        assert_eq!(result.subject, "ui commit");
        assert!(controller.model.rows.is_empty());
        assert!(controller.model.commit_message.is_empty());
    }

    #[test]
    fn git_015_view_adapts_two_hunks_to_inline_and_side_by_side() {
        let before = "one\nold-a\nthree\nfour\nold-b\nsix\n";
        let after = "one\nnew-a\nthree\nfour\nnew-b\nsix\n";
        let model = build_diff_model(
            "file.txt",
            before,
            after,
            DiffOptions {
                ignore_whitespace: false,
                context_lines: 0,
            },
        );
        assert_eq!(model.hunks.len(), 2);
        let inline = DiffViewModel::from_model(&model, DiffViewMode::Inline, DiffKind::Text);
        assert_eq!(
            inline
                .rows
                .iter()
                .map(|r| (
                    r.original_line_no,
                    r.modified_line_no,
                    r.kind,
                    r.text.as_str()
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(2), None, DiffLineKind::Removed, "old-a"),
                (None, Some(2), DiffLineKind::Added, "new-a"),
                (Some(5), None, DiffLineKind::Removed, "old-b"),
                (None, Some(5), DiffLineKind::Added, "new-b"),
            ]
        );
        let paired = DiffViewModel::from_model(&model, DiffViewMode::SideBySide, DiffKind::Text);
        assert_eq!(
            paired
                .rows
                .iter()
                .map(|r| (r.original_line_no, r.modified_line_no, r.kind))
                .collect::<Vec<_>>(),
            vec![
                (Some(2), Some(2), DiffLineKind::Added),
                (Some(5), Some(5), DiffLineKind::Added),
            ]
        );
        let mut nav = paired;
        assert_eq!(nav.next_hunk(), Some(0));
        assert_eq!(nav.next_hunk(), Some(1));
    }

    #[test]
    fn git_019_external_modification_reflected_within_2s() {
        let repo = Repo::new();
        let mut watcher = TreeWatcher::new(&repo.path, Duration::from_millis(5)).unwrap();
        let mut refresher = StatusRefresher::new(20);
        std::fs::write(repo.path.join("outside.txt"), "external\n").unwrap();
        let started = Instant::now();
        wait_until("external git status refresh", || {
            if let Some(token) = refresher.tick(&mut watcher, elapsed_ms(started)) {
                assert!(refresher.apply(repo.status(), token));
                true
            } else {
                false
            }
        });
        assert!(
            refresher
                .latest()
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.path == "outside.txt")
        );
    }

    #[test]
    fn git_019_out_of_order_poll_results_keep_newest() {
        let repo = Repo::new();
        let mut refresher = StatusRefresher::new(0);
        refresher.notify_changed_at(0);
        let older = refresher.poll_due(0).unwrap();
        refresher.notify_changed_at(1);
        let newer = refresher.poll_due(1).unwrap();
        let mut newest_status = repo.status();
        newest_status.branch.ahead = Some(0);
        assert!(refresher.apply(newest_status, newer));
        let mut old_status = repo.status();
        old_status.branch.ahead = Some(2);
        assert!(!refresher.apply(old_status, older));
        assert_eq!(refresher.latest().unwrap().branch.ahead, Some(0));
    }

    fn elapsed_ms(started: Instant) -> u64 {
        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    #[test]
    fn git_019_stale_poll_does_not_overwrite_post_push_ahead_count() {
        let repo = Repo::new();
        let mut refresher = StatusRefresher::new(0);
        refresher.notify_changed_at(0);
        let token = refresher.poll_due(0).unwrap();
        let mut post_push = repo.status();
        post_push.branch.ahead = Some(0);
        refresher.mutation_completed(post_push);
        let mut stale = repo.status();
        stale.branch.ahead = Some(2);
        assert!(!refresher.apply(stale, token));
        assert_eq!(refresher.latest().unwrap().branch.ahead, Some(0));
    }
}
