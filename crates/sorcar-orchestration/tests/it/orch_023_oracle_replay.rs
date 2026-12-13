//! ORCH-023 replay of Orca's exported DAG convergence evaluator.

use serde_json::Value;
use sorcar_core::RunId;
use sorcar_core::store::Store;
use sorcar_orchestration::dag::{self, ConvergenceState};
use sorcar_orchestration::model::{Run, RunStatus, Task, TaskStatus};
use sorcar_orchestration::store::OrchStore;

const CASES: &str = include_str!("../../../../parity/ORCH-023/cases.jsonl");
const KNOWN_DIFFS: &[usize] = &[4];

fn task_statuses(counts: &Value) -> Vec<TaskStatus> {
    [
        "pending",
        "ready",
        "dispatched",
        "completed",
        "failed",
        "blocked",
    ]
    .into_iter()
    .flat_map(|name| {
        let status = match name {
            "pending" => TaskStatus::Pending,
            "ready" => TaskStatus::Ready,
            "dispatched" => TaskStatus::Dispatched,
            "completed" => TaskStatus::Completed,
            "failed" => TaskStatus::Failed,
            "blocked" => TaskStatus::Blocked,
            _ => unreachable!(),
        };
        std::iter::repeat_n(status, counts[name].as_u64().unwrap_or(0) as usize)
    })
    .collect()
}

fn rust_convergence(counts: &Value) -> (String, Option<String>) {
    let core = Store::open_in_memory().expect("in-memory store");
    let conn = core.conn();
    let run_id: RunId = "run_oracle".into();
    let store = OrchStore::new(conn);
    store
        .insert_run(&Run {
            id: run_id.clone(),
            objective: "oracle replay".into(),
            coordinator: "coord_oracle".into(),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: None,
            created_at: 1,
        })
        .expect("insert run");
    for (index, status) in task_statuses(counts).into_iter().enumerate() {
        store
            .insert_task(&Task {
                id: format!("task_{index}").into(),
                run_id: run_id.clone(),
                title: format!("Task {index}"),
                spec: format!("Task {index}"),
                display_name: None,
                status,
                deps: Vec::new(),
                parent: None,
                result: None,
                note: None,
                attempt_series: 0,
                created_at: index as i64 + 1,
                updated_at: index as i64 + 1,
            })
            .expect("insert task");
    }
    let convergence = dag::convergence(conn, &run_id).expect("evaluate convergence");
    let state = match convergence.state {
        ConvergenceState::Empty => "empty",
        ConvergenceState::AllDone => "all_done",
        ConvergenceState::Stuck => "stuck",
        ConvergenceState::InProgress => "in_progress",
    };
    (state.into(), convergence.message)
}

#[test]
fn orch_023_oracle_replay_dag_convergence() {
    let mut count = 0;
    let mut known_diffs_seen = Vec::new();
    let mut mismatches = Vec::new();
    for (index, line) in CASES
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let case: Value = serde_json::from_str(line).expect("recorded case is JSON");
        assert_eq!(case["fn"], "evaluateCounts");
        let counts = &case["args"][0];
        let want = &case["ok"];
        let (got_state, got_message) = rust_convergence(counts);
        let orca_state = want["state"].as_str().unwrap_or_default();
        if index + 1 == KNOWN_DIFFS[0] {
            // Orca reports `active` and logs stuck; Sorcar exposes `stuck` as a state.
            if got_state == orca_state {
                mismatches.push(format!(
                    "known-diff case {} unexpectedly matches",
                    index + 1
                ));
            } else if got_state == "stuck" {
                known_diffs_seen.push(index + 1);
            } else {
                mismatches.push(format!(
                    "known-diff case {} changed: Rust state={got_state}",
                    index + 1
                ));
            }
        } else {
            // Orca uses transport labels `all-done`/`active`; Sorcar uses feature wire labels.
            let want_state = match orca_state {
                "all-done" => "all_done",
                "active" => "in_progress",
                other => other,
            };
            if got_state != want_state {
                mismatches.push(format!(
                    "case {}: Orca state={orca_state}, Rust={got_state}",
                    index + 1
                ));
            }
        }
        let got_message = got_message.unwrap_or_default();
        let want_message = want["logs"]
            .as_array()
            .and_then(|logs| logs.first())
            .and_then(Value::as_str)
            .unwrap_or_default();
        if got_message != want_message {
            mismatches.push(format!(
                "case {}: Orca message={want_message:?}, Rust={got_message:?}",
                index + 1
            ));
        }
        count += 1;
    }
    assert_eq!(count, 5, "all recording cases must be replayed");
    assert_eq!(
        known_diffs_seen, KNOWN_DIFFS,
        "known difference must remain explicit"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
