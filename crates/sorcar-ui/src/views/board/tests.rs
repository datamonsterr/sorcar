//! UI-011 board view tests: gpui `TestAppContext` + `FakeBridge`.

use crate::model::bridge::FakeBridge;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::{BoardView, InputTarget};

fn card(id: &str, title: &str, status: &str, display: &str) -> Value {
    json!({
        "taskId": id, "title": title, "status": status, "display": display,
        "deps": [], "liveDispatch": null, "badges": [], "note": null
    })
}

fn dispatch(id: &str, harness: &str, account: &str, state: &str) -> Value {
    json!({
        "id": id, "soRunId": "so_1", "soState": state, "harness": harness,
        "account": account, "model": "m", "branch": "b", "worktree": null
    })
}

fn column(status: &str, title: &str, cards: Vec<Value>) -> Value {
    json!({ "status": status, "title": title, "cards": cards })
}

fn board_json() -> Value {
    let mut running = card("task_3", "Build parser", "dispatched", "dispatched");
    running["liveDispatch"] = dispatch("ctx_3", "claude", "work-a", "running");
    running["note"] = json!("halfway through the grammar");
    let mut review = card("task_4", "Write docs", "dispatched", "pending_review");
    review["liveDispatch"] = dispatch("ctx_4", "codex", "work-b", "pending_review");
    review["badges"] = json!([{ "kind": "reviewPending" }]);
    let mut pending = card("task_2", "Wire UI", "pending", "pending");
    pending["deps"] = json!([
        { "taskId": "task_1", "status": "completed" },
        { "taskId": "task_3", "status": "dispatched" }
    ]);
    json!({
        "run": {
            "id": "run_1", "objective": "Ship it", "coordinator": "coord",
            "status": "active", "convergence": { "state": "in_progress", "message": null }
        },
        "columns": [
            column("pending", "Pending", vec![pending]),
            column("ready", "Ready", vec![card("task_5", "Lint", "ready", "ready")]),
            column("blocked", "Blocked", vec![]),
            column("dispatched", "In Progress", vec![running, review]),
            column("completed", "Completed", vec![card("task_1", "Setup", "completed", "completed")]),
            column("failed", "Failed", vec![]),
        ],
        "inbox": { "unreadCount": 1, "unreadHighPriorityCount": 0, "oldestUnreadSubjects": ["Which db?"] }
    })
}

fn message(id: &str, kind: &str, subject: &str) -> Value {
    json!({
        "id": id, "seq": 1, "runId": "run_1", "from": "dispatch:ctx_3", "to": "coordinator",
        "msgType": kind, "subject": subject, "body": "details", "priority": "normal",
        "taskId": "task_3", "dispatchId": "ctx_3", "soRunId": "so_1", "options": [],
        "threadId": null, "payload": null, "read": false, "answered": false, "createdAt": 1
    })
}

fn review_json() -> Value {
    json!({
        "dispatchId": "ctx_4", "taskId": "task_4", "soRunId": "so_1", "state": "pending_review",
        "base": "main", "branch": "so/x", "stat": " 1 file changed", "truncated": false,
        "files": [{ "path": "a.md", "patch": "diff --git a/a.md b/a.md\n@@ -1 +1 @@\n-old\n+new\n" }],
        "actions": [], "checks": [], "failedChecks": []
    })
}

fn bridge() -> FakeBridge {
    let fake = FakeBridge::new();
    fake.set_default("orchestration.board", Ok(board_json()));
    fake.set_default(
        "orchestration.inbox",
        Ok(json!([
            message("msg_1", "question", "Which db?"),
            message("msg_2", "escalation", "Disk full"),
            message("msg_3", "status", "fyi")
        ])),
    );
    fake.set_default("orchestration.review", Ok(review_json()));
    fake.set_default("orchestration.accept", Ok(json!({})));
    fake.set_default("orchestration.reject", Ok(json!({})));
    fake.set_default("orchestration.reply", Ok(json!({})));
    fake
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    fake: &FakeBridge,
    run: Option<&str>,
) -> (Entity<BoardView>, &'a mut VisualTestContext) {
    let shared: crate::model::bridge::SharedBridge = std::sync::Arc::new(fake.clone());
    let run = run.map(str::to_string);
    let (view, visual) = cx.add_window_view(|_, cx| BoardView::new(shared, run, cx));
    visual.run_until_parked();
    (view, visual)
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no element {selector}"));
    visual.simulate_click(bounds.center(), Modifiers::none());
    visual.run_until_parked();
}

fn open_review_card(view: &Entity<BoardView>, visual: &mut VisualTestContext) {
    view.update(visual, |v, cx| v.open_card("task_4", cx));
    visual.run_until_parked();
}

#[gpui::test]
fn ui_011_board_groups_cards_by_column_with_worker_and_note(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, None);
    // No run id given: the runtime's default run is used.
    assert_eq!(fake.calls_to("orchestration.board")[0], json!({}));
    assert_eq!(
        fake.calls_to("orchestration.inbox")[0],
        json!({ "run": "run_1" })
    );
    view.read_with(visual, |v, _| {
        let board = &v.snapshot().unwrap().board;
        assert_eq!(board.run.objective, "Ship it");
        let titles: Vec<&str> = board.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Pending",
                "Ready",
                "Blocked",
                "In Progress",
                "Completed",
                "Failed"
            ]
        );
        let progress = &board.columns[3].cards;
        assert_eq!(progress.len(), 2);
        let running = &progress[0];
        assert_eq!(
            crate::model::board::worker_label(running).unwrap(),
            "claude/work-a"
        );
        assert_eq!(running.note.as_deref(), Some("halfway through the grammar"));
        assert_eq!(progress[1].display, "pending_review");
        assert_eq!(board.columns[4].cards[0].task_id, "task_1");
    });
}

#[gpui::test]
fn ui_011_pending_review_card_offers_accept_reject_and_diff(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, Some("run_1"));
    assert_eq!(
        fake.calls_to("orchestration.board")[0],
        json!({ "run": "run_1" })
    );
    // A card that is not at the review gate offers no review actions.
    view.update(visual, |v, cx| v.open_card("task_3", cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("board-accept").is_none());
    assert!(fake.calls_to("orchestration.review").is_empty());

    open_review_card(&view, visual);
    assert_eq!(
        fake.calls_to("orchestration.review"),
        [json!({ "run": "run_1", "dispatch": "ctx_4" })]
    );
    assert!(visual.debug_bounds("board-accept").is_some());
    assert!(visual.debug_bounds("board-accept-merge").is_some());
    // Reject is offered but disabled until feedback is typed.
    assert!(visual.debug_bounds("board-reject-disabled").is_some());
    view.read_with(visual, |v, _| {
        let review = v.review().unwrap();
        assert_eq!(review.files[0].path, "a.md");
        let (lines, cut) = crate::model::board::diff_lines(review);
        assert_eq!(cut, 0);
        assert!(lines.iter().any(|(_, l)| l == "+new"));
    });
}

#[gpui::test]
fn ui_011_accept_and_merge_only_from_explicit_button(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, Some("run_1"));
    open_review_card(&view, visual);

    click(visual, "board-accept");
    assert_eq!(
        fake.calls_to("orchestration.accept"),
        [json!({ "run": "run_1", "dispatch": "ctx_4", "merge": false })]
    );

    open_review_card(&view, visual);
    click(visual, "board-accept-merge");
    let calls = fake.calls_to("orchestration.accept");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1]["merge"], json!(true));
    // The board refreshes after every action.
    assert!(fake.calls_to("orchestration.board").len() >= 3);
}

#[gpui::test]
fn ui_011_reject_requires_feedback_and_sends_it(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, Some("run_1"));
    open_review_card(&view, visual);

    view.update(visual, |v, cx| v.reject(cx));
    visual.run_until_parked();
    assert!(fake.calls_to("orchestration.reject").is_empty());
    view.update(visual, |v, cx| {
        v.input.update(cx, |i, cx| i.reset("   ", "", cx))
    });
    visual.run_until_parked();
    assert!(!view.read_with(visual, |v, cx| v.reject_enabled(cx)));
    assert!(visual.debug_bounds("board-reject-disabled").is_some());

    view.update(visual, |v, cx| {
        v.input.update(cx, |i, cx| i.reset("add tests", "", cx));
    });
    visual.run_until_parked();
    assert!(view.read_with(visual, |v, cx| v.reject_enabled(cx)));
    click(visual, "board-reject");
    assert_eq!(
        fake.calls_to("orchestration.reject"),
        [json!({ "run": "run_1", "dispatch": "ctx_4", "feedback": "add tests" })]
    );
}

#[gpui::test]
fn ui_011_inbox_shows_questions_and_reply_calls_orchestration_reply(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, Some("run_1"));
    view.read_with(visual, |v, _| {
        let ids: Vec<&str> = v
            .snapshot()
            .unwrap()
            .inbox
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(ids, ["msg_1", "msg_2"]); // question + escalation, not the status mail
    });
    // An empty answer is not sent.
    view.update(visual, |v, cx| {
        v.set_input_target(Some(InputTarget::Reply("msg_1".into())), cx)
    });
    view.update(visual, |v, cx| v.reply("msg_1", cx));
    visual.run_until_parked();
    assert!(fake.calls_to("orchestration.reply").is_empty());

    view.update(visual, |v, cx| {
        v.input.update(cx, |i, cx| i.reset("postgres", "", cx))
    });
    view.update(visual, |v, cx| v.submit_input(cx));
    visual.run_until_parked();
    assert_eq!(
        fake.calls_to("orchestration.reply"),
        [json!({ "id": "msg_1", "body": "postgres" })]
    );
    assert!(view.read_with(visual, |v, _| v.input_target.is_none()));
}

#[gpui::test]
fn ui_011_card_shows_dependencies_with_status(cx: &mut TestAppContext) {
    let fake = bridge();
    let (view, visual) = open(cx, &fake, Some("run_1"));
    view.read_with(visual, |v, _| {
        let board = &v.snapshot().unwrap().board;
        let card = crate::model::board::find_card(board, "task_2").unwrap();
        let labels: Vec<String> = card
            .deps
            .iter()
            .map(crate::model::board::dep_label)
            .collect();
        assert_eq!(labels, ["task_1 (completed)", "task_3 (dispatched)"]);
    });
}

#[gpui::test]
fn ui_011_no_run_shows_empty_state(cx: &mut TestAppContext) {
    let fake = FakeBridge::new();
    fake.set_default(
        "orchestration.board",
        Err(crate::model::bridge::BridgeError::new(
            -32602,
            "Run is required",
        )),
    );
    let (view, visual) = open(cx, &fake, None);
    assert!(visual.debug_bounds("board-new-orchestration").is_some());
    view.read_with(visual, |v, _| {
        assert!(v.snapshot().is_none());
        assert_eq!(v.error.as_deref(), Some("Run is required"));
    });
}

#[gpui::test]
fn orch_031_board_creates_objective_tasks_and_dispatches_once(cx: &mut TestAppContext) {
    let fake = bridge();
    fake.set_default("orchestration.run-create", Ok(json!({ "id": "run_1" })));
    fake.set_default("orchestration.task-create", Ok(json!({ "id": "task_new" })));
    fake.set_default(
        "orchestration.worker-start",
        Ok(json!({
            "dispatchId": "dispatch_5", "soRunId": "so_worker_5", "state": "running",
            "harness": "codex", "workspace": "/tmp/worker-5"
        })),
    );
    let (view, visual) = open(cx, &fake, Some("run_1"));

    assert!(visual.debug_bounds("board-add-task").is_some());
    view.update(visual, |v, cx| v.open_card("task_5", cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("board-dispatch-task_5").is_some());
    click(visual, "board-dispatch-task_5");
    assert!(visual.debug_bounds("board-harness-codex").is_some());
    click(visual, "board-harness-codex");
    click(visual, "board-dispatch-confirm");
    visual.run_until_parked();
    assert_eq!(
        fake.calls_to("orchestration.worker-start"),
        [json!({
            "run": "run_1", "task": "task_5", "harness": "codex"
        })]
    );
    assert!(fake.calls_to("orchestration.worker-start").len() == 1);
    view.update(visual, |v, cx| v.refresh(cx));
    visual.run_until_parked();
    view.update(visual, |v, cx| v.choose_dispatch("task_5", cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("board-harness-codex").is_none());
    assert_eq!(fake.calls_to("orchestration.worker-start").len(), 1);
}

#[gpui::test]
fn orch_031_board_creates_run_and_task_with_dependencies(cx: &mut TestAppContext) {
    let fake = FakeBridge::new();
    fake.reply(
        "orchestration.board",
        Err(crate::model::bridge::BridgeError::new(
            -32602,
            "Run is required",
        )),
    );
    fake.set_default("orchestration.board", Ok(board_json()));
    fake.set_default("orchestration.inbox", Ok(json!([])));
    fake.set_default("orchestration.run-create", Ok(json!({ "id": "run_1" })));
    fake.set_default("orchestration.task-create", Ok(json!({ "id": "task_6" })));
    let (view, visual) = open(cx, &fake, None);

    click(visual, "board-new-orchestration");
    view.update(visual, |v, cx| {
        v.input
            .update(cx, |i, cx| i.reset("Ship the search improvements", "", cx))
    });
    click(visual, "board-create-orchestration");
    visual.run_until_parked();
    assert_eq!(
        fake.calls_to("orchestration.run-create"),
        [json!({ "objective": "Ship the search improvements" })]
    );
    assert!(view.read_with(visual, |v, _| v.snapshot().is_some()));

    click(visual, "board-add-task");
    view.update(visual, |v, cx| {
        v.input
            .update(cx, |i, cx| i.reset("Implement parser", "", cx))
    });
    click(visual, "board-dependency-task_1");
    click(visual, "board-create-task");
    visual.run_until_parked();
    assert_eq!(
        fake.calls_to("orchestration.task-create"),
        [json!({
            "run": "run_1", "spec": "Implement parser", "title": "Implement parser", "deps": "[\"task_1\"]"
        })]
    );
}

#[gpui::test]
fn mesh_004_board_sends_machine_pin(cx: &mut TestAppContext) {
    let fake = bridge();
    fake.set_default(
        "settings.machines",
        Ok(json!([{"name":"builder","enabled":true,"status":"direct"}])),
    );
    fake.set_default("orchestration.worker-start", Ok(json!({})));
    let (view, visual) = open(cx, &fake, Some("run_1"));
    view.update(visual, |v, cx| v.open_card("task_5", cx));
    visual.run_until_parked();
    click(visual, "board-dispatch-task_5");
    click(visual, "board-harness-codex");
    click(visual, "board-machine-builder");
    click(visual, "board-dispatch-confirm");
    assert_eq!(
        fake.calls_to("orchestration.worker-start")[0]["machine"],
        "builder"
    );
}
