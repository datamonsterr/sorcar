//! ORCH-003 replay through Orca's SQLite-backed dependency completion path.

use serde_json::Value;
use sorcar_core::store::Store;
use sorcar_orchestration::dag::{self, NewTask};
use sorcar_orchestration::model::{Run, RunStatus, TaskStatus};
use sorcar_orchestration::store::OrchStore;

const CASES: &str = include_str!("../../../../parity/ORCH-003/cases.jsonl");

#[test]
fn orch_003_oracle_replay_dependency_completion_promotes_pending_tasks() {
    let case: Value = serde_json::from_str(CASES.lines().next().expect("recorded case"))
        .expect("recorded case is JSON");
    assert_eq!(case["fn"], "promoteAfterDependencies");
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
    let create = |id: &str| {
        dag::create_task(
            conn,
            NewTask {
                run_id: Some("run_oracle".into()),
                title: None,
                spec: id.into(),
                display_name: None,
                deps: Vec::new(),
                parent: None,
            },
        )
        .expect("create task")
    };
    let first = create("first");
    let second = create("second");
    let dependent = dag::create_task(
        conn,
        NewTask {
            run_id: Some("run_oracle".into()),
            title: None,
            spec: "dependent".into(),
            display_name: None,
            deps: vec![first.id.clone(), second.id.clone()],
            parent: None,
        },
    )
    .expect("create dependent task");
    dag::set_status(conn, &first.id, TaskStatus::Completed, None, false).expect("complete first");
    let after_first = store
        .get_task(&dependent.id)
        .unwrap()
        .unwrap()
        .status
        .as_str();
    dag::set_status(conn, &second.id, TaskStatus::Completed, None, false).expect("complete second");
    let after_second = store
        .get_task(&dependent.id)
        .unwrap()
        .unwrap()
        .status
        .as_str();
    let got = serde_json::json!({ "afterFirst": after_first, "afterSecond": after_second });
    assert_eq!(got, case["ok"]);
}
