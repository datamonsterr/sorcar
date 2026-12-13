use sorcar_core::store::Store;

use super::*;
use crate::model::{Dispatch, Run, RunStatus, WorktreeMode};

fn setup_run(conn: &Connection, id: &str) {
    OrchStore::new(conn)
        .insert_run(&Run {
            id: id.into(),
            objective: "test".to_string(),
            coordinator: "coord".to_string(),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: None,
            created_at: now_ms(),
        })
        .unwrap();
}

fn new_task(run_id: Option<&str>, spec: &str, deps: Vec<TaskId>) -> NewTask {
    NewTask {
        run_id: run_id.map(Into::into),
        title: None,
        spec: spec.to_string(),
        display_name: None,
        deps,
        parent: None,
    }
}

#[test]
fn orch_002_create_task_no_deps_is_ready() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let task = create_task(core.conn(), new_task(Some("run_1"), "first task", vec![])).unwrap();
    assert_eq!(task.status, TaskStatus::Ready);
}

#[test]
fn orch_002_create_task_with_pending_or_completed_dep() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let a = create_task(core.conn(), new_task(Some("run_1"), "task A", vec![])).unwrap();
    let b = create_task(
        core.conn(),
        new_task(Some("run_1"), "task B", vec![a.id.clone()]),
    )
    .unwrap();
    assert_eq!(b.status, TaskStatus::Pending);

    set_status(core.conn(), &a.id, TaskStatus::Completed, None, false).unwrap();
    let c = create_task(core.conn(), new_task(Some("run_1"), "task C", vec![a.id])).unwrap();
    assert_eq!(c.status, TaskStatus::Ready);
}

#[test]
fn orch_002_rejects_cross_run_dep_and_missing_run() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");
    setup_run(core.conn(), "run_2");

    let no_run = create_task(core.conn(), new_task(None, "orphan", vec![])).unwrap_err();
    assert_eq!(no_run.code, codes::INVALID_ARGUMENT);
    assert_eq!(no_run.message, "Run is required");

    let foreign = create_task(core.conn(), new_task(Some("run_2"), "foreign", vec![])).unwrap();
    let err = create_task(
        core.conn(),
        new_task(Some("run_1"), "local", vec![foreign.id.clone()]),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
    assert_eq!(
        err.message,
        format!("Dependency task {} must belong to run run_1", foreign.id)
    );

    let missing_dep = create_task(
        core.conn(),
        new_task(Some("run_1"), "bad", vec!["task_missing".into()]),
    )
    .unwrap_err();
    assert_eq!(missing_dep.code, codes::NOT_FOUND);
}

#[test]
fn orch_003_dependency_completion_promotes_pending_tasks() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let a = create_task(core.conn(), new_task(Some("run_1"), "A", vec![])).unwrap();
    let c = create_task(core.conn(), new_task(Some("run_1"), "C", vec![])).unwrap();
    let b = create_task(
        core.conn(),
        new_task(Some("run_1"), "B", vec![a.id.clone(), c.id.clone()]),
    )
    .unwrap();
    assert_eq!(b.status, TaskStatus::Pending);

    set_status(core.conn(), &a.id, TaskStatus::Completed, None, false).unwrap();
    assert_eq!(
        OrchStore::new(core.conn())
            .get_task(&b.id)
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Pending
    );

    set_status(core.conn(), &c.id, TaskStatus::Completed, None, false).unwrap();
    assert_eq!(
        OrchStore::new(core.conn())
            .get_task(&b.id)
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Ready
    );
}

#[test]
fn orch_003_replace_deps_refuses_cycles() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let a = create_task(core.conn(), new_task(Some("run_1"), "A", vec![])).unwrap();
    let b = create_task(
        core.conn(),
        new_task(Some("run_1"), "B", vec![a.id.clone()]),
    )
    .unwrap();
    let c = create_task(
        core.conn(),
        new_task(Some("run_1"), "C", vec![b.id.clone()]),
    )
    .unwrap();

    // Self-cycle
    let self_err = replace_deps(core.conn(), &a.id, vec![a.id.clone()]).unwrap_err();
    assert_eq!(self_err.code, codes::CONFLICT);

    // Transitive cycle: A -> C -> B -> A
    let cycle_err = replace_deps(core.conn(), &a.id, vec![c.id]).unwrap_err();
    assert_eq!(cycle_err.code, codes::CONFLICT);
}

#[test]
fn orch_022_decision_gates_block_and_resolve_idempotently() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let dep = create_task(core.conn(), new_task(Some("run_1"), "dep", vec![])).unwrap();
    let t = create_task(
        core.conn(),
        new_task(Some("run_1"), "gated", vec![dep.id.clone()]),
    )
    .unwrap();
    let g = create_gate(
        core.conn(),
        &t.id,
        "Proceed?".to_string(),
        vec!["yes".to_string(), "no".to_string()],
    )
    .unwrap();

    // Completing dep moves T to blocked, not ready, because gate G is pending.
    set_status(core.conn(), &dep.id, TaskStatus::Completed, None, false).unwrap();
    assert_eq!(
        OrchStore::new(core.conn())
            .get_task(&t.id)
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Blocked
    );

    // Resolving twice with the same answer succeeds and unblocks T to ready.
    let r1 = resolve_gate(core.conn(), &g.id, "yes").unwrap();
    assert_eq!(r1.status, GateStatus::Resolved);
    assert_eq!(r1.resolution.as_deref(), Some("yes"));
    assert_eq!(
        OrchStore::new(core.conn())
            .get_task(&t.id)
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Ready
    );

    let r2 = resolve_gate(core.conn(), &g.id, "yes").unwrap();
    assert_eq!(r2.resolution.as_deref(), Some("yes"));

    // Resolving with a different answer fails with answer_conflict.
    let conflict = resolve_gate(core.conn(), &g.id, "no").unwrap_err();
    assert_eq!(conflict.code, codes::ANSWER_CONFLICT);
}

#[test]
fn orch_023_dag_convergence_and_stuck_detection() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");

    let empty = convergence(core.conn(), &"run_1".into()).unwrap();
    assert_eq!(empty.state, ConvergenceState::Empty);

    let t1 = create_task(core.conn(), new_task(Some("run_1"), "T1", vec![])).unwrap();
    let in_prog = convergence(core.conn(), &"run_1".into()).unwrap();
    assert_eq!(in_prog.state, ConvergenceState::InProgress);

    create_gate(core.conn(), &t1.id, "Gate?".to_string(), vec![]).unwrap();
    let stuck = convergence(core.conn(), &"run_1".into()).unwrap();
    assert_eq!(stuck.state, ConvergenceState::Stuck);
    let msg = stuck.message.unwrap();
    assert!(
        msg.contains("1 tasks blocked with no active tasks"),
        "unexpected stuck message: {msg}"
    );

    set_status(core.conn(), &t1.id, TaskStatus::Completed, None, false).unwrap();
    let done = convergence(core.conn(), &"run_1".into()).unwrap();
    assert_eq!(done.state, ConvergenceState::AllDone);
}

#[test]
fn breaker_failures_and_coordinator_reset() {
    let core = Store::open_in_memory().unwrap();
    setup_run(core.conn(), "run_1");
    let store = OrchStore::new(core.conn());

    let mut t = create_task(core.conn(), new_task(Some("run_1"), "flaky", vec![])).unwrap();
    for attempt in 1..=BREAKER_LIMIT {
        store
            .insert_dispatch(&Dispatch {
                id: format!("ctx_{attempt}").into(),
                task_id: t.id.clone(),
                run_id: "run_1".into(),
                so_run_id: format!("so_{attempt}").into(),
                so_session_id: None,
                status: if attempt == BREAKER_LIMIT {
                    DispatchStatus::CircuitBroken
                } else {
                    DispatchStatus::Failed
                },
                so_state: "failed".to_string(),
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
            .unwrap();
    }

    assert_eq!(breaker_failures(core.conn(), &t).unwrap(), BREAKER_LIMIT);

    // Coordinator sets task back to ready -> starts a fresh attempt series.
    t = set_status(core.conn(), &t.id, TaskStatus::Ready, None, true).unwrap();
    assert_eq!(t.attempt_series, BREAKER_LIMIT);
    assert_eq!(breaker_failures(core.conn(), &t).unwrap(), 0);
}
