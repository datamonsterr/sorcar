use serde_json::json;

use super::*;
use crate::backend::{SoAcceptOutcome, SoDiff, SoError, SoRunState};
use crate::error::codes;
use crate::fake::run_info;
use crate::model::{DispatchStatus, MessageType, TaskStatus};

/// A dispatch started with review on and one check.
async fn reviewed(o: &Orch) -> (Run, Task, DispatchReceipt) {
    let run = new_run(o).await;
    let task = new_task(o, &run, "Implement the parser").await;
    let r = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            review: true,
            checks: vec!["cmd:cargo test".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    (run, task, r)
}

async fn to_pending_review(o: &Orch, r: &DispatchReceipt, check_ok: bool) {
    o.handle_event(event(
        &r.so_run_id,
        "check_result",
        json!({"name": "cmd:cargo test", "ok": check_ok, "detail": "exit 0"}),
    ))
    .await
    .unwrap();
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        json!({"from": "running", "to": "pending_review"}),
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn orch_018_passing_checks_show_pending_review_with_results() {
    let (o, fake) = setup();
    let (run, task, r) = reviewed(&o).await;
    let spec = &fake.spawns()[0].spec;
    assert!(spec.review);
    assert_eq!(spec.checks, vec!["cmd:cargo test"]);
    to_pending_review(&o, &r, true).await;
    let view = view_of(&o, &run, &task.id).await;
    assert_eq!(view.display, "pending_review");
    assert_eq!(view.task.status, TaskStatus::Dispatched);
    assert_eq!(view.check_results.len(), 1);
    assert_eq!(view.check_results[0]["ok"], json!(true));
    assert!(view.failed_checks.is_empty());
    let inbox = inbox_of(&o, &run).await;
    assert_eq!(inbox.last().unwrap().msg_type, MessageType::Review);
}

#[tokio::test]
async fn orch_018_failed_checks_mark_review_blocked() {
    let (o, _) = setup();
    let (run, task, r) = reviewed(&o).await;
    to_pending_review(&o, &r, false).await;
    let view = view_of(&o, &run, &task.id).await;
    assert_eq!(view.display, "pending_review_blocked");
    assert_eq!(view.failed_checks, vec!["cmd:cargo test"]);
    assert!(dispatch_of(&o, &r.dispatch_id).await.review_blocked);
}

const PATCH: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-x\n+y\n";

fn pending_run(so_run: &str, truncated: bool) -> crate::backend::SoRunInfo {
    let mut info = run_info(so_run, SoRunState::PendingReview);
    info.worktree = Some("/repo/.so/wt/1".into());
    info.branch = Some("so/parser-1".into());
    info.diff = Some(SoDiff {
        base: "abc123".into(),
        branch: "so/parser-1".into(),
        stat: " src/a.rs | 2 +-\n README.md | 2 +-\n".into(),
        patch: PATCH.into(),
        truncated,
        error: None,
    });
    info
}

#[tokio::test]
async fn orch_019_review_shows_base_branch_stat_and_files() {
    let (o, fake) = setup();
    let (_, task, r) = reviewed(&o).await;
    to_pending_review(&o, &r, true).await;
    fake.set_run(pending_run(&r.so_run_id, false));
    let view = o
        .review(DispatchSelector {
            task: Some(task.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(fake.get_runs().contains(&(r.so_run_id.clone(), true)));
    assert_eq!(view.base, "abc123");
    assert_eq!(view.branch, "so/parser-1");
    assert!(view.stat.contains("src/a.rs"));
    let paths: Vec<_> = view.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["src/a.rs", "README.md"]);
    assert!(view.files[0].patch.contains("+b"));
    assert!(!view.files[0].patch.contains("README"));
    assert_eq!(view.notice, None);
    assert!(view.actions.is_empty());
    assert_eq!(view.checks.len(), 1);
}

#[tokio::test]
async fn orch_019_truncated_diff_shows_notice_and_open_worktree() {
    let (o, fake) = setup();
    let (_, _, r) = reviewed(&o).await;
    fake.set_run(pending_run(&r.so_run_id, true));
    let view = o
        .review(DispatchSelector {
            dispatch: Some(r.dispatch_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(view.truncated);
    assert_eq!(view.notice.as_deref(), Some("diff truncated at 64 KiB"));
    assert_eq!(view.actions, vec!["open worktree"]);
    assert_eq!(view.worktree.as_deref(), Some("/repo/.so/wt/1"));
}

fn accept_input(r: &DispatchReceipt, merge: bool) -> AcceptInput {
    AcceptInput {
        target: DispatchSelector {
            dispatch: Some(r.dispatch_id.clone()),
            ..Default::default()
        },
        merge,
    }
}

#[tokio::test]
async fn orch_020_accept_without_merge_completes_and_shows_merge_command() {
    let (o, fake) = setup();
    let (_, task, r) = reviewed(&o).await;
    to_pending_review(&o, &r, true).await;
    fake.push_accept_result(Ok(SoAcceptOutcome {
        merged: false,
        branch: Some("so/parser-1".into()),
        merge_command: Some("git -C /repo merge so/parser-1".into()),
        note: None,
    }));
    let view = o.accept(accept_input(&r, false)).await.unwrap();
    assert_eq!(fake.accepts(), vec![(r.so_run_id.clone(), false)]);
    assert_eq!(
        view.merge_command.as_deref(),
        Some("git -C /repo merge so/parser-1")
    );
    let d = dispatch_of(&o, &r.dispatch_id).await;
    assert_eq!(d.status, DispatchStatus::Completed);
    assert_eq!(d.so_state, "succeeded");
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Completed);
}

#[tokio::test]
async fn orch_020_accept_with_merge_merges_and_worktree_goes_away() {
    let (o, fake) = setup();
    let (_, task, r) = reviewed(&o).await;
    o.handle_event(event(
        &r.so_run_id,
        "worktree_created",
        json!({"path": "/repo/.so/wt/1", "branch": "so/parser-1"}),
    ))
    .await
    .unwrap();
    to_pending_review(&o, &r, true).await;
    fake.push_accept_result(Ok(SoAcceptOutcome {
        merged: true,
        ..Default::default()
    }));
    let view = o.accept(accept_input(&r, true)).await.unwrap();
    assert!(view.merged);
    assert_eq!(fake.accepts(), vec![(r.so_run_id.clone(), true)]);
    o.handle_event(event(&r.so_run_id, "worktree_removed", json!({})))
        .await
        .unwrap();
    assert_eq!(dispatch_of(&o, &r.dispatch_id).await.worktree, None);
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Completed);
}

#[tokio::test]
async fn orch_020_merge_conflict_names_files_and_changes_nothing() {
    let (o, fake) = setup();
    let (run, task, r) = reviewed(&o).await;
    to_pending_review(&o, &r, true).await;
    let before = view_of(&o, &run, &task.id).await;
    fake.push_accept_result(Err(SoError::new(
        Some(-32010),
        "merge conflict in src/a.rs, README.md",
    )));
    let err = o.accept(accept_input(&r, true)).await.unwrap_err();
    assert_eq!(err.code, codes::SO_ERROR);
    assert!(err.message.contains("src/a.rs"));
    assert!(err.message.contains("README.md"));
    let after = view_of(&o, &run, &task.id).await;
    assert_eq!(after, before);
    assert_eq!(after.display, "pending_review");
}

#[tokio::test]
async fn orch_021_reject_resumes_and_task_is_dispatched() {
    let (o, fake) = setup();
    let (run, task, r) = reviewed(&o).await;
    to_pending_review(&o, &r, false).await;
    let d = o
        .reject(RejectInput {
            target: DispatchSelector {
                task: Some(task.id.clone()),
                ..Default::default()
            },
            feedback: "rename it".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        fake.rejects(),
        vec![(r.so_run_id.clone(), "rename it".into())]
    );
    assert_eq!(d.so_state, "running");
    let view = view_of(&o, &run, &task.id).await;
    assert_eq!(view.task.status, TaskStatus::Dispatched);
    assert_eq!(view.display, "dispatched");
}

#[tokio::test]
async fn orch_021_blank_feedback_is_refused_before_so() {
    let (o, fake) = setup();
    let (_, _, r) = reviewed(&o).await;
    for feedback in ["", "   \n\t"] {
        let err = o
            .reject(RejectInput {
                target: DispatchSelector {
                    dispatch: Some(r.dispatch_id.clone()),
                    ..Default::default()
                },
                feedback: feedback.into(),
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, codes::INVALID_ARGUMENT);
    }
    assert!(fake.rejects().is_empty());
}
