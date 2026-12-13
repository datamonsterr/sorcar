//! Native decisions, interruption and resuming a finished run.
use super::*;

#[gpui::test]
fn chat_021_deny_then_interrupt_keeps_the_run(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let env = sorcar_so::testing::SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &ok_script(CHAT_PROMPT, &[]));
    let script = crate::chat_runtime_tests::codex_script();
    let thread = "01a162ee-5ba3-7400-be98-4eb69d75fead";
    let steps = sorcar_so::testing::script(&[
        json!({"send":{"method":"turn/started","params":{"threadId":thread,"turn":{"id":"t1"}}}}),
        json!({"send":{"id":"R","method":"item/commandExecution/requestApproval","params":{"threadId":thread,"turnId":"t1","itemId":"cmd","command":"ls"}}}),
        json!({"expect_response":true}),
        json!({"expect":"turn/interrupt","check":{"/params/turnId":"t1"},"respond":{}}),
        json!({"send":{"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"t1","status":"interrupted","items":[]}}}}),
    ]);
    env.write_codex_account(
        "codex-a",
        1,
        &format!(
            "{}\n{steps}",
            script.lines().take(5).collect::<Vec<_>>().join("\n")
        ),
    );
    let runtime = ChatTestRuntime::start_with_env(profile.path(), env);
    let open = open_and_submit(cx, &repo, profile.path(), &runtime);
    let deadline = Instant::now() + WAIT_TIMEOUT;
    while open.visual.debug_bounds("chat-deny-1").is_none() {
        open.visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(50));
        open.visual.run_until_parked();
        assert!(Instant::now() < deadline, "approval was not shown");
    }
    let (chat, request) = open.chat_view.read_with(open.visual, |v, _| {
        let vm = v.vm.as_ref().unwrap();
        assert_eq!(vm.streaming.as_deref(), Some("Project"));
        let ItemView::Approval { request_id, .. } = &vm.items[1] else {
            panic!("expected approval")
        };
        (v.chat_id.clone().unwrap(), request_id.clone())
    });
    click(open.visual, "chat-deny-1");
    while open.visual.debug_bounds("chat-deny-1").is_some() {
        open.visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(50));
        open.visual.run_until_parked();
        assert!(Instant::now() < deadline, "no native decision confirmation");
    }
    assert!(
        runtime
            .bridge
            .call(
                "chat.decide",
                json!({"chat":chat,"requestId":request,"decision":"allow"})
            )
            .is_err()
    );
    click(open.visual, "chat-stop");
    loop {
        open.visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(50));
        open.visual.run_until_parked();
        if open.chat_view.read_with(open.visual, |v, _| {
            v.vm.as_ref().is_some_and(|vm| {
                vm.items
                    .iter()
                    .any(|item| matches!(item,ItemView::Notice{text} if text=="Stopped"))
            })
        }) {
            break;
        }
        assert!(Instant::now() < deadline, "no interruption notification");
    }
    let id = verify_run(&runtime, &open.workspace_path);
    let view = runtime
        .bridge
        .call("chat.show", json!({"chat":chat}))
        .unwrap();
    assert_eq!(view["runId"], id);
}

#[gpui::test]
fn chat_021_finished_codex_chat_resumes_original_thread(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let env = sorcar_so::testing::SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &ok_script(CHAT_PROMPT, &[]));
    let script = crate::chat_runtime_tests::codex_script();
    env.write_codex_account("codex-a", 4, &script);
    let fixture = env.dir().join("codex-a.jsonl");
    let log = env.dir().join("codex-a.log");
    let runtime = ChatTestRuntime::start_with_env(profile.path(), env);
    let events = runtime.bridge.subscribe("chat");
    let mut open = open_and_submit(cx, &repo, profile.path(), &runtime);
    let chat = wait_for_done(&mut open, &events);
    wait_for_view_done(&mut open, &chat);
    let run = verify_run(&runtime, &open.workspace_path);
    let next = script
        .replace("thread/start", "thread/resume")
        .replace("Project summary.", "Tests complete.")
        .replace("\"t1\"", "\"t2\"");
    std::fs::write(fixture, next).expect("second turn");
    let prompt = "continue with the tests";
    open.chat_view
        .update(open.visual, |v, cx| v.submit(prompt.to_owned(), cx));
    assert_eq!(wait_for_done(&mut open, &events), chat);
    assert_eq!(verify_run(&runtime, &open.workspace_path), run);
    let transcript = runtime
        .bridge
        .call("chat.show", json!({"chat":chat}))
        .unwrap()
        .to_string();
    assert!(
        transcript.contains(prompt) && transcript.contains("Tests complete."),
        "{transcript}"
    );
    let frames = std::fs::read_to_string(log).unwrap();
    assert!(
        frames
            .lines()
            .any(|l| l.contains("thread/resume")
                && l.contains("01a162ee-5ba3-7400-be98-4eb69d75fead"))
    );
}
