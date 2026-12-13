//! ORCH-022 replay through Orca's SQLite-backed create/resolve gate entry points.

use serde_json::{Value, json};
use sorcar_core::store::Store;
use sorcar_orchestration::dag::{self, NewTask};
use sorcar_orchestration::error::codes;
use sorcar_orchestration::model::{Run, RunStatus, TaskStatus};
use sorcar_orchestration::store::OrchStore;

const CASES: &str = include_str!("../../../../parity/ORCH-022/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/ORCH-022/known-diffs.txt");

#[test]
fn orch_022_oracle_replay_gate_holds_until_dependencies_and_answer() {
    let case: Value = serde_json::from_str(CASES.lines().next().expect("recorded case"))
        .expect("recorded case is JSON");
    assert_eq!(case["fn"], "resolveGateCase");
    let core = Store::open_in_memory().expect("in-memory store");
    let conn = core.conn();
    let store = OrchStore::new(conn);
    store
        .insert_run(&Run {
            id: "run_oracle".into(),
            objective: "oracle replay".into(),
            coordinator: "coord_oracle".into(),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: None,
            created_at: 1,
        })
        .expect("insert run");
    let dependency = dag::create_task(
        conn,
        NewTask {
            run_id: Some("run_oracle".into()),
            title: None,
            spec: "dependency".into(),
            display_name: None,
            deps: Vec::new(),
            parent: None,
        },
    )
    .expect("create dependency");
    let task = dag::create_task(
        conn,
        NewTask {
            run_id: Some("run_oracle".into()),
            title: None,
            spec: "gated".into(),
            display_name: None,
            deps: vec![dependency.id.clone()],
            parent: None,
        },
    )
    .expect("create gated task");
    let gate =
        dag::create_gate(conn, &task.id, "Proceed?".into(), Vec::new()).expect("create gate");
    let initial = store.get_task(&task.id).unwrap().unwrap().status.as_str();
    dag::set_status(conn, &dependency.id, TaskStatus::Completed, None, false)
        .expect("complete dependency");
    let after_dependency = store.get_task(&task.id).unwrap().unwrap().status.as_str();
    let first = dag::resolve_gate(conn, &gate.id, "yes").expect("resolve gate");
    let replay = dag::resolve_gate(conn, &gate.id, "yes").expect("replay same answer");
    let conflict = dag::resolve_gate(conn, &gate.id, "no").unwrap_err();
    assert_eq!(conflict.code, codes::ANSWER_CONFLICT);
    let got = json!({
        "initial": initial,
        "afterDependency": after_dependency,
        "resolution": first.resolution,
        "replayResolution": replay.resolution,
        "finalTaskStatus": store.get_task(&task.id).unwrap().unwrap().status.as_str(),
        "conflict": conflict.code
    });
    assert_eq!(got["initial"], "pending");
    assert_eq!(case["ok"]["initial"], "blocked");
    let known_diff_case = KNOWN_DIFFS
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().next())
        .and_then(|number| number.parse::<usize>().ok());
    assert_eq!(
        known_diff_case,
        Some(1),
        "initial gate timing difference is recorded"
    );
    assert_eq!(got["afterDependency"], case["ok"]["afterDependency"]);
    assert_eq!(got["resolution"], case["ok"]["resolution"]);
    assert_eq!(got["replayResolution"], case["ok"]["replayResolution"]);
    assert_eq!(got["finalTaskStatus"], case["ok"]["finalTaskStatus"]);
    assert_eq!(got["conflict"], case["ok"]["conflict"]);
}
