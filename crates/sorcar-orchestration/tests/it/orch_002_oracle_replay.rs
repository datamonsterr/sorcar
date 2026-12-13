//! ORCH-002 replay through Orca's real SQLite-backed `createTask` entry point.

use serde_json::{Value, json};
use sorcar_core::store::Store;
use sorcar_orchestration::dag::{self, NewTask};
use sorcar_orchestration::error::codes;
use sorcar_orchestration::model::{Run, RunStatus, TaskStatus};
use sorcar_orchestration::store::OrchStore;

const CASES: &str = include_str!("../../../../parity/ORCH-002/cases.jsonl");

fn setup_run(store: &OrchStore<'_>, id: &str) {
    store
        .insert_run(&Run {
            id: id.into(),
            objective: "oracle replay".into(),
            coordinator: "coord_oracle".into(),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: None,
            created_at: 1,
        })
        .expect("insert run");
}

fn new_task(run_id: Option<&str>, id: &str, deps: Vec<String>) -> NewTask {
    NewTask {
        run_id: run_id.map(Into::into),
        title: None,
        spec: id.to_string(),
        display_name: None,
        deps: deps.into_iter().map(Into::into).collect(),
        parent: None,
    }
}

fn task_result(task: &sorcar_orchestration::model::Task) -> Value {
    // Sorcar creates UUID task IDs while Orca's fixture uses stable IDs. The
    // behavior under test is dependency membership and resulting status.
    json!({
        "status": task.status.as_str(),
        "deps": task.deps.iter().map(|_| "task_dep").collect::<Vec<_>>(),
    })
}

fn replay(input: &Value) -> Value {
    let kind = input["kind"].as_str().expect("case kind");
    let core = Store::open_in_memory().expect("in-memory store");
    let conn = core.conn();
    let store = OrchStore::new(conn);
    setup_run(&store, "run_legacy_local");
    if kind == "cross_run" {
        setup_run(&store, "run_other");
        store
            .insert_task(&sorcar_orchestration::model::Task {
                id: "task_foreign".into(),
                run_id: "run_other".into(),
                title: "foreign".into(),
                spec: "foreign".into(),
                display_name: None,
                status: TaskStatus::Ready,
                deps: Vec::new(),
                parent: None,
                result: None,
                note: None,
                attempt_series: 0,
                created_at: 1,
                updated_at: 1,
            })
            .expect("insert foreign dependency");
    }
    let result = match kind {
        "missing_run" => dag::create_task(conn, new_task(None, "orphan", Vec::new()))
            .map(|task| task_result(&task)),
        "cross_run" => dag::create_task(
            conn,
            new_task(
                Some("run_legacy_local"),
                "task_local",
                vec!["task_foreign".into()],
            ),
        )
        .map(|task| task_result(&task)),
        "no_deps" => dag::create_task(
            conn,
            new_task(Some("run_legacy_local"), "task_new", Vec::new()),
        )
        .map(|task| task_result(&task)),
        _ => {
            let dependency = dag::create_task(
                conn,
                new_task(Some("run_legacy_local"), "task_dep", Vec::new()),
            )
            .expect("create dependency");
            if kind == "completed_dep" {
                dag::set_status(conn, &dependency.id, TaskStatus::Completed, None, false)
                    .expect("complete dependency");
            }
            dag::create_task(
                conn,
                new_task(
                    Some("run_legacy_local"),
                    "task_new",
                    vec![dependency.id.to_string()],
                ),
            )
            .map(|task| task_result(&task))
        }
    };
    match result {
        Ok(value) => value,
        Err(error) if error.code == codes::NOT_FOUND => {
            json!({ "error": error.message })
        }
        Err(error) => json!({ "error": error.message }),
    }
}

#[test]
fn orch_002_oracle_replay_create_task_with_dependencies() {
    let mut count = 0;
    let mut mismatches = Vec::new();
    for (index, line) in CASES
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let case: Value = serde_json::from_str(line).expect("recorded case is JSON");
        assert_eq!(case["fn"], "createTaskCase");
        let got = replay(&case["args"][0]);
        if got != case["ok"] {
            mismatches.push(format!(
                "case {}: Orca={}, Rust={got}",
                index + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 5, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
