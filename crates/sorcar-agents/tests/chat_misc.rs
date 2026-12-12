//! Spawn params, status mapping, tools, naming, notifications and history:
//! CHAT-001/008/009/011/014/017/018 and ACCT-009.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod common;

use chrono::Duration;
use common::*;
use serde_json::json;
use so_core::{Choice, Harness, Isolation, RunState};
use sorcar_agents::history::{ChatRecord, list_history};
use sorcar_agents::naming::{MAX_TITLE_CHARS, chat_title};
use sorcar_agents::notify::{Cooldown, Notifier, completion_for};
use sorcar_agents::spawn::{ChatStartRequest, resolve_pins, to_spawn_params};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::tools::{
    MAX_TOOL_PREVIEW_LENGTH, ToolState, clip_head, clip_tail, ellipsize, tool_label, utf16_len,
};

fn request(harness: Option<&str>, model: Option<&str>, account: Option<&str>) -> ChatStartRequest {
    ChatStartRequest {
        workspace_path: "/work/w".into(),
        harness: harness.map(String::from),
        model_ref: model.map(String::from),
        account: account.map(String::from),
        prompt: "hi".into(),
        name: None,
    }
}

#[test]
fn chat_001_spawn_params_use_workspace_cwd_isolation_none_and_prose_result() {
    let p = to_spawn_params(&request(Some("codex"), None, None));
    assert_eq!(p.prompt.as_deref(), Some("hi"));
    assert_eq!(p.cwd.as_deref(), Some("/work/w"));
    assert_eq!(p.harness.as_deref(), Some("codex"));
    assert_eq!(p.isolation, Some(Isolation::None));
    assert!(p.prose_result);
    assert!(!p.wait, "a chat does not block on the run");
}

#[test]
fn chat_001_auto_harness_leaves_routing_to_so() {
    for h in [None, Some("auto"), Some("AUTO"), Some(" ")] {
        let p = to_spawn_params(&request(h, None, None));
        assert_eq!(p.harness, None, "{h:?}");
        assert_eq!(p.account, None);
    }
}

#[test]
fn chat_008_maps_run_states() {
    use ChatStatus::*;
    let table = [
        (RunState::Queued, Queued),
        (RunState::Starting, Working),
        (RunState::Running, Working),
        (RunState::Waiting, Waiting),
        (RunState::Stalled, Stalled),
        (RunState::Failed, Failed),
        (RunState::Succeeded, Done),
    ];
    for (state, expected) in table {
        assert_eq!(ChatStatus::from_run_state(state), expected, "{state:?}");
    }
    assert_eq!(ChatStatus::from_run_state(RunState::Escalated), Stalled);
    assert_eq!(ChatStatus::from_run_state(RunState::PendingReview), Waiting);
    assert_eq!(ChatStatus::from_run_state(RunState::Cancelled), Cancelled);
}

#[test]
fn chat_009_model_ref_pins_harness_model_and_effort() {
    let p = to_spawn_params(&request(
        Some("codex"),
        Some("codex/gpt-6.1-sol/high"),
        None,
    ));
    assert_eq!(p.harness.as_deref(), Some("codex"));
    assert_eq!(p.model.as_deref(), Some("gpt-6.1-sol"));
    assert_eq!(p.effort.as_deref(), Some("high"));
    // With harness auto the ref still pins the harness.
    let auto = resolve_pins(None, Some("codex/gpt-6.1-sol/high"));
    assert_eq!(auto.harness.as_deref(), Some("codex"));
    // A plain model name passes through.
    let plain = resolve_pins(Some("claude"), Some("sonnet"));
    assert_eq!(
        (plain.model.as_deref(), plain.effort),
        (Some("sonnet"), None)
    );
}

#[test]
fn chat_009_contradicting_ref_is_passed_through_for_so_to_refuse() {
    let p = to_spawn_params(&request(
        Some("claude"),
        Some("codex/gpt-6.1-sol/high"),
        None,
    ));
    assert_eq!(p.harness.as_deref(), Some("claude"));
    assert_eq!(p.model.as_deref(), Some("codex/gpt-6.1-sol/high"));
    assert_eq!(p.effort, None);
}

#[test]
fn chat_009_model_list_comes_from_so_catalog_choices() {
    let mut view = harnesses(vec![]);
    view.choices = vec![
        "codex/gpt-6.1-sol/high".parse::<Choice>().unwrap(),
        "claude/sonnet".parse::<Choice>().unwrap(),
        "codex/gpt-6.1-mini".parse::<Choice>().unwrap(),
    ];
    let ids: Vec<String> = sorcar_agents::accounts::choices_for_harness(&view, Harness::Codex)
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(ids, vec!["codex/gpt-6.1-sol/high", "codex/gpt-6.1-mini"]);
}

#[test]
fn acct_009_pinned_account_is_passed_to_the_spawn() {
    let p = to_spawn_params(&request(Some("codex"), None, Some("codex-acc2")));
    assert_eq!(p.account.as_deref(), Some("codex-acc2"));
    assert_eq!(
        to_spawn_params(&request(Some("codex"), None, Some(""))).account,
        None
    );
}

#[test]
fn chat_011_title_comes_from_the_first_message() {
    assert_eq!(
        chat_title(
            "Fix the login redirect bug in auth.rs",
            Some(Harness::Codex)
        ),
        "Fix the login redirect bug in auth.rs"
    );
    assert_eq!(
        chat_title("  Fix\n\nthe   bug\t now ", None),
        "Fix the bug now"
    );
}

#[test]
fn chat_011_long_first_message_is_clipped_at_a_word_to_at_most_60_chars() {
    let long = "Please refactor the whole authentication module so that every handler uses the shared session extractor";
    let t = chat_title(long, Some(Harness::Claude));
    assert!(t.chars().count() <= MAX_TITLE_CHARS, "{t}");
    assert!(t.ends_with('…'), "{t}");
    assert!(long.starts_with(t.trim_end_matches('…')), "{t}");
    let unbroken = chat_title(&"x".repeat(500), None);
    assert!(unbroken.chars().count() <= MAX_TITLE_CHARS);
}

#[test]
fn chat_011_empty_first_message_gives_harness_chat() {
    assert_eq!(chat_title("", Some(Harness::Codex)), "Codex Chat");
    assert_eq!(
        chat_title(" \n\t\u{200b}", Some(Harness::Claude)),
        "Claude Chat"
    );
    assert_eq!(chat_title("", None), "Agent Chat");
}

#[test]
fn chat_014_cooldown_collapses_alerts_within_5000_ms() {
    let base = 1_700_000_000_000_i64;
    let run = |stamps: &[i64]| {
        let mut c = Cooldown::new();
        stamps
            .iter()
            .map(|t| c.reserve("key", *t))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        run(&[base, base + 1000, base + 5000]),
        vec![true, false, true]
    );
    assert_eq!(
        run(&[base, base, base + 4_999, base + 5_000]),
        vec![true, false, false, true]
    );
    assert_eq!(
        run(&[base, base - 1, base - 4_999, base - 5_000]),
        vec![true, false, false, true]
    );
    assert_eq!(
        run(&[base + 200, base, base + 5_100, base + 5_200]),
        vec![true, false, false, true]
    );
}

#[test]
fn chat_014_cooldown_is_per_chat() {
    let mut c = Cooldown::new();
    assert!(c.reserve("a", 0));
    assert!(c.reserve("b", 1));
    assert!(!c.reserve("a", 2));
}

#[test]
fn chat_014_three_completion_alerts_fire_at_t_and_t_plus_5000() {
    let mut n = Notifier::new();
    let t = 10_000;
    let fired: Vec<bool> = [t, t + 1000, t + 5000]
        .iter()
        .map(|at| {
            n.on_run_finished("chat-1", RunState::Succeeded, false, *at)
                .notify
        })
        .collect();
    assert_eq!(fired, vec![true, false, true]);
    // Unread marking is not deduplicated.
    assert!(
        n.on_run_finished("chat-1", RunState::Succeeded, false, t + 1)
            .mark_unread
    );
}

#[test]
fn chat_014_background_success_marks_unread_focused_does_not() {
    let bg = completion_for(RunState::Succeeded, false);
    assert!(bg.mark_unread && bg.notify);
    let fg = completion_for(RunState::Succeeded, true);
    assert!(!fg.mark_unread && !fg.notify);
}

#[test]
fn chat_014_failed_or_cancelled_run_is_not_marked_unread_as_done() {
    for state in [RunState::Failed, RunState::Cancelled] {
        let c = completion_for(state, false);
        assert!(!c.mark_unread && !c.notify, "{state:?}");
    }
    assert_eq!(
        ChatStatus::from_run_state(RunState::Failed),
        ChatStatus::Failed
    );
}

#[test]
fn chat_017_truncation_never_splits_an_emoji_at_the_cut() {
    let prefix = format!("echo {}", "a".repeat(73));
    assert_eq!(
        ellipsize(&format!("{prefix}😀 tail"), MAX_TOOL_PREVIEW_LENGTH),
        format!("{prefix}…")
    );
    // A ZWJ family sequence is one grapheme: it is dropped whole, never cut in the middle.
    let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
    let cut = ellipsize(
        &format!("{}{family}{}", "a".repeat(75), "b".repeat(20)),
        MAX_TOOL_PREVIEW_LENGTH,
    );
    assert_eq!(cut, format!("{}…", "a".repeat(75)));
    assert!(utf16_len(&cut) <= MAX_TOOL_PREVIEW_LENGTH);
    assert_eq!(clip_head("a😀b", 2), "a");
    assert_eq!(clip_tail("a😀b", 2), "b");
    assert_eq!(ellipsize("short", 80), "short");
}

#[test]
fn chat_017_long_emoji_path_keeps_a_clean_tail() {
    let name = format!("🟢{}", "x".repeat(78));
    let input = json!({"file_path": format!("/Users/me/Code Projects/{name}")});
    let label = tool_label("Read", ToolState::Done, Some(&input));
    assert_eq!(label.target, format!("…{}", "x".repeat(78)));
}

#[test]
fn chat_017_plan_tool_label_shows_the_in_progress_step() {
    let steps = json!([
        {"status": "done", "title": "build"},
        {"status": "in_progress", "title": "Write tests"},
        {"status": "pending", "title": "ship"}
    ]);
    let done = tool_label(
        "update_steps",
        ToolState::Done,
        Some(&json!({ "steps": steps })),
    );
    assert_eq!(done.target, "Write tests");
    assert_eq!(done.text(), "Write tests");
    assert_eq!(done.verb.as_deref(), Some("Updated plan"));
    let running = tool_label(
        "update_steps",
        ToolState::Running,
        Some(&json!({ "steps": steps })),
    );
    assert_eq!(running.verb.as_deref(), Some("Updating plan"));
    // Antigravity sends the list as JSON text.
    let as_text = json!({ "steps": steps.to_string() });
    assert_eq!(
        tool_label("update_steps", ToolState::Done, Some(&as_text)).target,
        "Write tests"
    );
}

#[test]
fn chat_017_plan_label_falls_back_to_first_unfinished_then_empty() {
    let waiting = json!({"steps": [
        {"status": "done", "title": "a"},
        {"status": "pending"},
        {"status": "pending", "title": "c"}
    ]});
    assert_eq!(
        tool_label("update_steps", ToolState::Done, Some(&waiting)).target,
        "c"
    );
    let finished = json!({"steps": [{"status": "done", "title": "a"}]});
    let l = tool_label("update_steps", ToolState::Done, Some(&finished));
    assert_eq!(l.target, "");
    assert_eq!(l.text(), "Updated plan");
    let todos = json!({"todos": [{"status": "in_progress", "content": "Run lints"}]});
    assert_eq!(
        tool_label("TodoWrite", ToolState::Done, Some(&todos)).target,
        "Run lints"
    );
}

#[test]
fn chat_017_plain_tool_row_is_just_the_name() {
    assert_eq!(tool_label("Bash", ToolState::Done, None).text(), "Bash");
    let with_arg = tool_label(
        "Bash",
        ToolState::Done,
        Some(&json!({"command": "ls   -la\n"})),
    );
    assert_eq!(with_arg.text(), "Bash ls -la");
}

fn record(id: &str, ws: &str, title: &str, first: &str, minutes: i64) -> ChatRecord {
    ChatRecord {
        id: id.into(),
        workspace: ws.into(),
        title: title.into(),
        harness: Some(Harness::Codex),
        account: Some("codex-a".into()),
        model: None,
        run_id: Some(format!("run-{id}")),
        first_message: first.into(),
        created_at: now(),
        last_activity: now() + Duration::minutes(minutes),
        unread: false,
        status: ChatStatus::Done,
    }
}

#[test]
fn chat_018_history_is_scoped_to_the_workspace_newest_first() {
    let all = vec![
        record("a", "/w1", "old", "x", 1),
        record("b", "/w2", "other", "x", 5),
        record("c", "/w1/", "new", "x", 9),
        record("d", "/w1", "mid", "x", 4),
    ];
    let ids: Vec<&str> = list_history(&all, Some("/w1"), None)
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, vec!["c", "d", "a"]);
    assert_eq!(list_history(&all, None, None).len(), 4);
}

#[test]
fn chat_018_search_matches_title_or_first_message_case_insensitively() {
    let all = vec![
        record("a", "/w1", "Fix LOGIN redirect", "please look", 1),
        record("b", "/w1", "Refactor", "the Login form is broken", 2),
        record("c", "/w1", "Docs", "write readme", 3),
    ];
    let ids: Vec<&str> = list_history(&all, Some("/w1"), Some("login"))
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, vec!["b", "a"]);
    assert_eq!(list_history(&all, Some("/w1"), Some("  ")).len(), 3);
    assert!(list_history(&all, Some("/w1"), Some("nomatch")).is_empty());
}
