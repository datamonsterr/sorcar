//! Chat view tests: FakeBridge scripted runtime, assertions on view state, calls and elements.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use sorcar_agents::composer::QueuedCard;
use sorcar_agents::status::ChatStatus;
use sorcar_agents::tools::ToolState;
use sorcar_agents::view::{
    ChatViewModel, ComposerView, ErrorBanner, HeaderView, ItemView, QuestionView,
};

use crate::model::bridge::{BridgeError, FakeBridge};
use crate::model::chat::{header_text, transcript_lines};
use crate::views::shell::prompt_input::PromptInputEvent;

use super::{ChatView, ChatViewEvent};

fn vm(status: ChatStatus, items: Vec<ItemView>) -> ChatViewModel {
    ChatViewModel {
        header: HeaderView {
            harness: "Codex".into(),
            account: Some("codex-a".into()),
            model: Some("gpt-6.1-sol".into()),
        },
        status,
        items,
        streaming: None,
        queued: vec![],
        composer: ComposerView {
            draft: String::new(),
            submit_label: if status.is_busy() { "Queue" } else { "Send" }.into(),
            stop_visible: status.is_live(),
        },
        question: None,
        banner: None,
    }
}

fn user(id: &str, text: &str) -> ItemView {
    ItemView::User {
        id: id.into(),
        text: text.into(),
        send_state: "sent".into(),
        error: None,
        retry: false,
        not_answered: false,
    }
}

fn assistant(id: &str, text: &str) -> ItemView {
    ItemView::Assistant {
        id: id.into(),
        text: text.into(),
    }
}

fn j(v: &ChatViewModel) -> Value {
    serde_json::to_value(v).unwrap()
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    bridge: &FakeBridge,
    chat: Option<&str>,
) -> (Entity<ChatView>, &'a mut VisualTestContext) {
    let b = Arc::new(bridge.clone());
    let chat = chat.map(str::to_string);
    let (view, visual) = cx.add_window_view(move |_, cx| ChatView::new(b, chat, "/w".into(), cx));
    visual.run_until_parked();
    (view, visual)
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let b = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no element {selector}"));
    visual.simulate_click(b.center(), Modifiers::default());
    visual.run_until_parked();
}

fn lines(view: &Entity<ChatView>, visual: &mut VisualTestContext) -> Vec<String> {
    view.read_with(visual, |v, _| transcript_lines(v.vm.as_ref().unwrap()))
}

fn bridge_with(chat_view: &ChatViewModel) -> FakeBridge {
    let b = FakeBridge::new();
    b.set_default("chat.view", Ok(j(chat_view)));
    b.set_default("chat.list", Ok(json!({"chats": []})));
    b.set_default("account.list", Ok(json!({"rows": [], "choices": []})));
    b
}

#[gpui::test]
fn chat_001_header_shows_harness_account_model(cx: &mut TestAppContext) {
    let b = bridge_with(&vm(ChatStatus::Working, vec![user("u1", "hi")]));
    let (view, visual) = open(cx, &b, Some("c1"));
    let text = view.read_with(visual, |v, _| header_text(v.vm.as_ref().unwrap()));
    assert_eq!(text, "Codex · codex-a · gpt-6.1-sol");
    assert!(visual.debug_bounds("chat-header").is_some());
    assert_eq!(b.calls_to("chat.view")[0], json!({"chat": "c1"}));
}

#[gpui::test]
fn chat_002_transcript_renders_tool_row_done_in_order(cx: &mut TestAppContext) {
    let items = vec![
        user("u1", "go"),
        assistant("a1", "working"),
        ItemView::Tool {
            id: "t1".into(),
            label: "Bash".into(),
            verb: None,
            state: ToolState::Done,
        },
        ItemView::Notice {
            text: "Stopped".into(),
        },
    ];
    let b = bridge_with(&vm(ChatStatus::Done, items));
    let (view, visual) = open(cx, &b, Some("c1"));
    assert_eq!(
        lines(&view, visual),
        vec!["You: go", "working", "✓ Bash", "Stopped"]
    );
    for n in 0..4 {
        let sel: &'static str = ["chat-item-0", "chat-item-1", "chat-item-2", "chat-item-3"][n];
        assert!(visual.debug_bounds(sel).is_some(), "{sel}");
    }
}

#[gpui::test]
fn chat_004_queued_cards_render_in_order_and_delete_calls_delete_card(cx: &mut TestAppContext) {
    let mut v = vm(ChatStatus::Working, vec![user("u1", "go")]);
    v.queued = vec![
        QueuedCard {
            id: "q1".into(),
            text: "one".into(),
        },
        QueuedCard {
            id: "q2".into(),
            text: "two".into(),
        },
    ];
    let b = bridge_with(&v);
    let (view, visual) = open(cx, &b, Some("c1"));
    let first = visual.debug_bounds("chat-queued-q1").unwrap();
    let second = visual.debug_bounds("chat-queued-q2").unwrap();
    assert!(first.origin.y < second.origin.y);
    assert_eq!(
        view.read_with(visual, |v, _| v
            .vm
            .as_ref()
            .unwrap()
            .composer
            .submit_label
            .clone()),
        "Queue"
    );
    click(visual, "chat-queued-delete-q2");
    assert_eq!(
        b.calls_to("chat.deleteCard"),
        vec![json!({"chat": "c1", "card": "q2"})]
    );
}

#[gpui::test]
fn chat_005_not_sent_message_offers_retry(cx: &mut TestAppContext) {
    let items = vec![
        ItemView::User {
            id: "u1".into(),
            text: "hello".into(),
            send_state: "not_sent".into(),
            error: Some("boom".into()),
            retry: true,
            not_answered: false,
        },
        user("u2", "fine"),
    ];
    let b = bridge_with(&vm(ChatStatus::Done, items));
    let (view, visual) = open(cx, &b, Some("c1"));
    assert!(lines(&view, visual)[0].contains("not sent: boom"));
    assert!(visual.debug_bounds("chat-retry-u2").is_none());
    click(visual, "chat-retry-u1");
    assert_eq!(
        b.calls_to("chat.retry"),
        vec![json!({"chat": "c1", "message": "u1"})]
    );
}

#[gpui::test]
fn chat_006_stop_calls_chat_stop_and_marks_not_answered(cx: &mut TestAppContext) {
    let items = vec![ItemView::User {
        id: "u1".into(),
        text: "steer".into(),
        send_state: "sent".into(),
        error: None,
        retry: false,
        not_answered: true,
    }];
    let b = bridge_with(&vm(ChatStatus::Working, items));
    let (view, visual) = open(cx, &b, Some("c1"));
    assert!(lines(&view, visual)[0].ends_with("(not answered)"));
    click(visual, "chat-stop");
    assert_eq!(b.calls_to("chat.stop"), vec![json!({"chat": "c1"})]);
}

#[gpui::test]
fn chat_007_question_choices_render_and_answer_calls_chat_answer(cx: &mut TestAppContext) {
    let mut v = vm(ChatStatus::Waiting, vec![]);
    v.question = Some(QuestionView {
        text: "which database?".into(),
        choices: vec!["sqlite".into(), "postgres".into()],
    });
    let b = bridge_with(&v);
    let (_view, visual) = open(cx, &b, Some("c1"));
    assert!(visual.debug_bounds("chat-choice-1").is_some());
    click(visual, "chat-choice-0");
    assert_eq!(
        b.calls_to("chat.answer"),
        vec![json!({"chat": "c1", "text": "sqlite"})]
    );
}

#[gpui::test]
fn chat_007_free_text_answer_uses_composer(cx: &mut TestAppContext) {
    let mut v = vm(ChatStatus::Waiting, vec![]);
    v.question = Some(QuestionView {
        text: "name?".into(),
        choices: vec![],
    });
    let b = bridge_with(&v);
    let (view, visual) = open(cx, &b, Some("c1"));
    let input = view.read_with(visual, |v, _| v.input.clone());
    input.update(visual, |_, cx| {
        cx.emit(PromptInputEvent::Submit("bob".into()))
    });
    visual.run_until_parked();
    assert_eq!(
        b.calls_to("chat.answer"),
        vec![json!({"chat": "c1", "text": "bob"})]
    );
    assert!(b.calls_to("chat.send").is_empty());
}

#[gpui::test]
fn chat_009_model_picker_lists_catalog_and_start_pins_model(cx: &mut TestAppContext) {
    let b = FakeBridge::new();
    b.set_default("chat.list", Ok(json!({"chats": []})));
    b.set_default(
        "account.list",
        Ok(json!({
            "rows": [{"name": "codex-a", "harness": "codex"}, {"name": "cl", "harness": "claude"}],
            "choices": ["codex/gpt-6.1-sol/high", "codex/gpt-6.1-sol/low", "claude/opus"],
        })),
    );
    b.set_default(
        "chat.start",
        Ok(json!({"chatId": "c9", "view": j(&vm(ChatStatus::Working, vec![user("u1", "hi")]))})),
    );
    let (view, visual) = open(cx, &b, None);
    click(visual, "pick-harness-codex");
    assert!(
        visual
            .debug_bounds("pick-model-codex/gpt-6.1-sol/high")
            .is_some()
    );
    assert!(visual.debug_bounds("pick-model-claude/opus").is_none());
    assert!(visual.debug_bounds("pick-account-codex-a").is_some());
    click(visual, "pick-account-codex-a");
    click(visual, "pick-model-codex/gpt-6.1-sol/high");
    view.update(visual, |v, cx| v.submit("hi".into(), cx));
    visual.run_until_parked();
    assert_eq!(
        b.calls_to("chat.start"),
        vec![json!({
            "workspace": "/w", "prompt": "hi", "harness": "codex",
            "account": "codex-a", "model": "codex/gpt-6.1-sol/high"
        })]
    );
    assert_eq!(
        view.read_with(visual, |v, _| v.chat_id.clone()),
        Some("c9".into())
    );
    assert_eq!(lines(&view, visual), vec!["You: hi"]);
}

#[gpui::test]
fn chat_015_failover_divider_and_usage_banner(cx: &mut TestAppContext) {
    let mut v = vm(
        ChatStatus::Failed,
        vec![
            ItemView::Divider {
                text: "Switched from codex-a to codex-b".into(),
            },
            ItemView::Notice {
                text: "Usage limit reached — resets in 2h".into(),
            },
        ],
    );
    v.banner = Some(ErrorBanner {
        message: "Usage limit reached — resets in 2h".into(),
        open_accounts: true,
    });
    let b = bridge_with(&v);
    let (view, visual) = open(cx, &b, Some("c1"));
    assert_eq!(lines(&view, visual)[0], "Switched from codex-a to codex-b");
    assert!(visual.debug_bounds("chat-banner").is_some());
    assert!(visual.debug_bounds("chat-open-accounts").is_some());
}

#[gpui::test]
fn chat_018_chat_list_scoped_and_newest_first(cx: &mut TestAppContext) {
    let b = bridge_with(&vm(ChatStatus::Done, vec![user("u1", "x")]));
    b.set_default(
        "chat.list",
        Ok(json!({"chats": [
            {"id": "new", "title": "Newest", "status": "done"},
            {"id": "old", "title": "Oldest", "status": "done"},
        ]})),
    );
    let (view, visual) = open(cx, &b, Some("old"));
    assert_eq!(b.calls_to("chat.list")[0], json!({"workspace": "/w"}));
    let a = visual.debug_bounds("chat-list-new").unwrap();
    let c = visual.debug_bounds("chat-list-old").unwrap();
    assert!(a.origin.y < c.origin.y);
    click(visual, "chat-list-new");
    assert_eq!(
        view.read_with(visual, |v, _| v.chat_id.clone()),
        Some("new".into())
    );
    assert_eq!(b.calls_to("chat.focus"), vec![json!({"chat": "new"})]);
    assert_eq!(
        b.calls_to("chat.view").last().unwrap(),
        &json!({"chat": "new"})
    );
    click(visual, "chat-new");
    assert_eq!(view.read_with(visual, |v, _| v.chat_id.clone()), None);
}

#[gpui::test]
fn chat_019_start_failure_banner_links_accounts(cx: &mut TestAppContext) {
    let b = FakeBridge::new();
    b.set_default("chat.list", Ok(json!({"chats": []})));
    b.set_default(
        "chat.start",
        Err(BridgeError::new(-32004, "no account is eligible")),
    );
    let (view, visual) = open(cx, &b, None);
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = events.clone();
    let _sub = visual.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &ChatViewEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
    });
    view.update(visual, |v, cx| v.submit("hi".into(), cx));
    visual.run_until_parked();
    assert!(view.read_with(visual, |v, _| v.chat_id.is_none()));
    assert!(visual.debug_bounds("chat-banner").is_some());
    click(visual, "chat-open-accounts");
    assert_eq!(*events.lock().unwrap(), vec![ChatViewEvent::OpenAccounts]);
}

#[gpui::test]
fn chat_event_refetches_view_and_shows_new_assistant_message(cx: &mut TestAppContext) {
    let b = bridge_with(&vm(ChatStatus::Working, vec![user("u1", "go")]));
    b.reply(
        "chat.view",
        Ok(j(&vm(ChatStatus::Working, vec![user("u1", "go")]))),
    );
    b.reply(
        "chat.view",
        Ok(j(&vm(
            ChatStatus::Working,
            vec![user("u1", "go"), assistant("a1", "streamed reply")],
        ))),
    );
    let (view, visual) = open(cx, &b, Some("c1"));
    assert_eq!(lines(&view, visual).len(), 1);
    // an event for another chat does not refetch
    b.emit("chat", json!({"chatId": "other", "kind": "updated"}));
    visual.executor().advance_clock(Duration::from_millis(100));
    visual.run_until_parked();
    assert_eq!(b.calls_to("chat.view").len(), 1);
    b.emit("chat", json!({"chatId": "c1", "kind": "updated"}));
    visual.executor().advance_clock(Duration::from_millis(100));
    visual.run_until_parked();
    assert_eq!(b.calls_to("chat.view").len(), 2);
    assert_eq!(lines(&view, visual), vec!["You: go", "streamed reply"]);
}

#[gpui::test]
fn chat_send_existing_uses_chat_send(cx: &mut TestAppContext) {
    let b = bridge_with(&vm(ChatStatus::Done, vec![user("u1", "go")]));
    let (view, visual) = open(cx, &b, Some("c1"));
    view.update(visual, |v, cx| v.submit("  more ".into(), cx));
    visual.run_until_parked();
    assert_eq!(
        b.calls_to("chat.send"),
        vec![json!({"chat": "c1", "text": "more"})]
    );
}
