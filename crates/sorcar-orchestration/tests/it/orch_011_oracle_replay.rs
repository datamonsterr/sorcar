//! ORCH-011 replay of Orca's real SQLite dispatch-failure transition.

use serde_json::{Value, json};
use sorcar_core::store::Store;
use sorcar_orchestration::dag::{self, BREAKER_LIMIT, NewTask};
use sorcar_orchestration::model::{
    Dispatch, DispatchStatus, Run, RunStatus, TaskStatus, WorktreeMode,
};
use sorcar_orchestration::store::OrchStore;

const CASES: &str = include_str!("../../../../parity/ORCH-011/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/ORCH-011/known-diffs.txt");

#[test]
fn orch_011_oracle_replay_failure_breaker_and_reset() {
    let case: Value = serde_json::from_str(CASES.lines().next().expect("recorded case"))
        .expect("recorded case is JSON");
    assert_eq!(case["fn"], "failAttempts");
    let core = Store::open_in_memory().expect("in-memory store");
    let conn = core.conn();
    let store = OrchStore::new(conn);
    store
        .insert_run(&Run {
            id: "run_legacy_local".into(),
            objective: "oracle replay".into(),
            coordinator: "coord_oracle".into(),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: None,
            created_at: 1,
        })
        .expect("insert run");
    let mut task = dag::create_task(
        conn,
        NewTask {
            run_id: Some("run_legacy_local".into()),
            title: None,
            spec: "breaker task".into(),
            display_name: None,
            deps: Vec::new(),
            parent: None,
        },
    )
    .expect("create task");
    let mut attempts = Vec::new();
    for attempt in 1..=BREAKER_LIMIT {
        let status = if attempt == BREAKER_LIMIT {
            DispatchStatus::CircuitBroken
        } else {
            DispatchStatus::Failed
        };
        store
            .insert_dispatch(&Dispatch {
                id: format!("ctx_{attempt}").into(),
                task_id: task.id.clone(),
                run_id: "run_legacy_local".into(),
                so_run_id: format!("so_{attempt}").into(),
                so_session_id: None,
                status,
                so_state: "failed".into(),
                attempt,
                harness: None,
                account: None,
                model: None,
                worktree_mode: WorktreeMode::New,
                cwd: None,
                worktree: None,
                branch: None,
                warnings: Vec::new(),
                review: false,
                checks: Vec::new(),
                review_blocked: false,
                failed_checks: Vec::new(),
                check_results: Vec::new(),
                result: None,
                created_at: i64::from(attempt),
                finished_at: Some(i64::from(attempt)),
            })
            .expect("insert failed dispatch");
        let failures = dag::breaker_failures(conn, &task).expect("count breaker failures");
        let task_status = if failures >= BREAKER_LIMIT {
            TaskStatus::Failed
        } else {
            TaskStatus::Ready
        };
        attempts.push(json!({
            "dispatch": status.as_str(),
            "failureCount": failures,
            "task": task_status.as_str()
        }));
    }
    task = dag::set_status(conn, &task.id, TaskStatus::Ready, None, true).expect("reset series");
    let reset_count = dag::breaker_failures(conn, &task).expect("count fresh series");
    let want = &case["ok"];
    assert_eq!(json!(attempts), want["attempts"]);
    // Orca keeps its cumulative per-dispatch failure_count (4); Sorcar starts a fresh series (0).
    assert_ne!(
        reset_count,
        want["afterCoordinatorReset"]["failureCount"]
            .as_u64()
            .unwrap() as u32
    );
    let known_diff_case = KNOWN_DIFFS
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().next())
        .and_then(|number| number.parse::<usize>().ok());
    assert_eq!(
        known_diff_case,
        Some(1),
        "the reset difference stays explicitly listed"
    );
}
