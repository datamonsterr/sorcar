use serde_json::json;
use sorcar_core::store::Store;

use crate::model::{
    Dispatch, DispatchStatus, Gate, GateStatus, Message, MessageType, Priority, Run, RunStatus,
    Task, TaskStatus, WorktreeMode,
};
use crate::store::{OrchStore, RequestRecord};

fn sample_run(id: &str, created_at: i64) -> Run {
    Run {
        id: id.into(),
        objective: format!("ship {id}"),
        coordinator: "coord".to_string(),
        status: RunStatus::Active,
        so_session_id: Some("sess_1".into()),
        cwd: Some("/tmp/repo".to_string()),
        created_at,
    }
}

fn sample_task(id: &str, run_id: &str, status: TaskStatus, created_at: i64) -> Task {
    Task {
        id: id.into(),
        run_id: run_id.into(),
        title: format!("Title {id}"),
        spec: format!("Spec {id}"),
        display_name: Some(format!("Display {id}")),
        status,
        deps: Vec::new(),
        parent: None,
        result: None,
        note: None,
        attempt_series: 0,
        created_at,
        updated_at: created_at,
    }
}

#[test]
fn store_runs_round_trip_and_newest_first() {
    let core = Store::open_in_memory().unwrap();
    let store = OrchStore::new(core.conn());

    let r1 = sample_run("run_1", 100);
    let r2 = sample_run("run_2", 200);
    store.insert_run(&r1).unwrap();
    store.insert_run(&r2).unwrap();

    assert_eq!(store.get_run(&"run_1".into()).unwrap(), Some(r1.clone()));
    assert_eq!(store.get_run(&"missing".into()).unwrap(), None);

    let runs = store.list_runs().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].id, "run_2");
    assert_eq!(runs[1].id, "run_1");

    let mut updated = r1;
    updated.status = RunStatus::Closed;
    store.update_run(&updated).unwrap();
    assert_eq!(store.get_run(&"run_1".into()).unwrap(), Some(updated));
}

#[test]
fn store_tasks_deps_and_orch_026_ready_filter() {
    let core = Store::open_in_memory().unwrap();
    let store = OrchStore::new(core.conn());
    store.insert_run(&sample_run("run_1", 100)).unwrap();

    let t1 = sample_task("task_1", "run_1", TaskStatus::Pending, 10);
    let mut t2 = sample_task("task_2", "run_1", TaskStatus::Ready, 20);
    t2.deps = vec!["task_1".into()];
    let t3 = sample_task("task_3", "run_1", TaskStatus::Completed, 30);

    store.insert_task(&t1).unwrap();
    store.insert_task(&t2).unwrap();
    store.insert_task(&t3).unwrap();

    assert_eq!(store.get_task(&"task_2".into()).unwrap(), Some(t2));
    assert_eq!(store.get_deps(&"task_2".into()).unwrap(), vec!["task_1"]);

    // ORCH-026: task-list --ready lists only ready tasks.
    let ready = store
        .list_tasks(Some(&"run_1".into()), Some(TaskStatus::Ready))
        .unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].id, "task_2");

    store
        .replace_deps(&"task_2".into(), &["task_1".into(), "task_3".into()])
        .unwrap();
    assert_eq!(
        store.get_deps(&"task_2".into()).unwrap(),
        vec!["task_1", "task_3"]
    );
    assert_eq!(
        store.get_task(&"task_2".into()).unwrap().unwrap().deps,
        vec!["task_1", "task_3"]
    );
}

#[test]
fn store_dispatches_round_trip_and_queries() {
    let core = Store::open_in_memory().unwrap();
    let store = OrchStore::new(core.conn());
    store.insert_run(&sample_run("run_1", 100)).unwrap();
    store
        .insert_task(&sample_task("task_1", "run_1", TaskStatus::Dispatched, 10))
        .unwrap();

    let d1 = Dispatch {
        id: "ctx_1".into(),
        task_id: "task_1".into(),
        run_id: "run_1".into(),
        so_run_id: "so_run_1".into(),
        so_session_id: Some("sess_1".into()),
        status: DispatchStatus::Dispatched,
        so_state: "running".to_string(),
        attempt: 1,
        harness: Some("codex".to_string()),
        account: Some("acct_1".to_string()),
        model: Some("gpt-5".to_string()),
        worktree_mode: WorktreeMode::New,
        cwd: Some("/repo".to_string()),
        worktree: Some("/wt/1".to_string()),
        branch: Some("so/task_1".to_string()),
        warnings: vec!["dirty tree".to_string()],
        review: true,
        checks: vec!["cmd:cargo test".to_string()],
        review_blocked: false,
        failed_checks: Vec::new(),
        check_results: vec![json!({"name": "cmd:cargo test", "ok": true})],
        result: None,
        created_at: 100,
        finished_at: None,
    };
    store.insert_dispatch(&d1).unwrap();

    assert_eq!(
        store.get_dispatch(&"ctx_1".into()).unwrap(),
        Some(d1.clone())
    );
    assert_eq!(
        store
            .find_dispatch_by_so_run_id(&"so_run_1".into())
            .unwrap(),
        Some(d1.clone())
    );
    assert_eq!(store.list_live_dispatches().unwrap().len(), 1);
    assert_eq!(
        store
            .list_dispatches_for_task(&"task_1".into())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .list_dispatches_for_run(&"run_1".into())
            .unwrap()
            .len(),
        1
    );

    let mut d1_done = d1;
    d1_done.status = DispatchStatus::Completed;
    d1_done.so_state = "succeeded".to_string();
    d1_done.result = Some("ok".to_string());
    d1_done.finished_at = Some(200);
    store.update_dispatch(&d1_done).unwrap();

    assert_eq!(store.get_dispatch(&"ctx_1".into()).unwrap(), Some(d1_done));
    assert!(store.list_live_dispatches().unwrap().is_empty());
}

#[test]
fn store_messages_fifo_read_and_answered() {
    let core = Store::open_in_memory().unwrap();
    let store = OrchStore::new(core.conn());
    store.insert_run(&sample_run("run_1", 100)).unwrap();

    for (idx, id) in ["msg_1", "msg_2"].iter().enumerate() {
        let msg = Message {
            id: (*id).into(),
            seq: 0,
            run_id: "run_1".into(),
            from: "dispatch:ctx_1".to_string(),
            to: "coordinator".to_string(),
            msg_type: MessageType::Question,
            subject: format!("Q{idx}"),
            body: "which db?".to_string(),
            priority: Priority::High,
            task_id: Some("task_1".into()),
            dispatch_id: Some("ctx_1".into()),
            so_run_id: Some("so_run_1".into()),
            options: vec!["sqlite".to_string(), "postgres".to_string()],
            thread_id: None,
            payload: json!({"k": idx}),
            read: false,
            answered: false,
            created_at: 100 + idx as i64,
        };
        let seq = store.insert_message(&msg).unwrap();
        assert!(seq > 0);
    }

    let unread = store.list_unread_messages("coordinator").unwrap();
    assert_eq!(unread.len(), 2);
    assert_eq!(unread[0].id, "msg_1");
    assert_eq!(unread[1].id, "msg_2");
    assert!(unread[0].seq < unread[1].seq);

    store.mark_message_read(&"msg_1".into()).unwrap();
    store.mark_message_answered(&"msg_1".into()).unwrap();
    let m1 = store.get_message(&"msg_1".into()).unwrap().unwrap();
    assert!(m1.read);
    assert!(m1.answered);

    let remaining = store.list_unread_messages("coordinator").unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "msg_2");
}

#[test]
fn store_gates_requests_seen_events_and_app_kv() {
    let core = Store::open_in_memory().unwrap();
    let store = OrchStore::new(core.conn());
    store.insert_run(&sample_run("run_1", 100)).unwrap();
    store
        .insert_task(&sample_task("task_1", "run_1", TaskStatus::Blocked, 10))
        .unwrap();

    let mut gate = Gate {
        id: "gate_1".into(),
        run_id: "run_1".into(),
        task_id: "task_1".into(),
        question: "Proceed?".to_string(),
        options: vec!["yes".to_string(), "no".to_string()],
        status: GateStatus::Pending,
        resolution: None,
        created_at: 100,
    };
    store.insert_gate(&gate).unwrap();
    assert_eq!(store.get_gate(&gate.id).unwrap(), Some(gate.clone()));
    assert_eq!(
        store.list_gates_for_task(&"task_1".into()).unwrap().len(),
        1
    );

    gate.status = GateStatus::Resolved;
    gate.resolution = Some("yes".to_string());
    store.update_gate(&gate).unwrap();
    assert_eq!(store.get_gate(&gate.id).unwrap(), Some(gate));

    let req = RequestRecord {
        request_id: "req_1".into(),
        method: "orchestration.worker-start".to_string(),
        params_hash: "abc123".to_string(),
        receipt_json: r#"{"ok":true}"#.to_string(),
        created_at: 500,
    };
    store.put_request(&req).unwrap();
    assert_eq!(store.get_request(&"req_1".into()).unwrap(), Some(req));

    let event_id = "evt_1".into();
    assert!(store.mark_event_seen(&event_id, 100).unwrap());
    assert!(!store.mark_event_seen(&event_id, 101).unwrap());

    assert_eq!(store.get_app("default_run:coord").unwrap(), None);
    store.set_app("default_run:coord", "run_1").unwrap();
    assert_eq!(
        store.get_app("default_run:coord").unwrap(),
        Some("run_1".to_string())
    );
    store.delete_app("default_run:coord").unwrap();
    assert_eq!(store.get_app("default_run:coord").unwrap(), None);
}
