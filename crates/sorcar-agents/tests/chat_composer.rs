//! Composer behaviour: queue, flush and slash commands: CHAT-004/007/012/016.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod common;

use common::*;
use so_core::{MessageKind, RunState};
use sorcar_agents::composer::{
    Composer, SlashCommand, SlashParse, answer_params, join_queued, parse_slash,
};
use sorcar_agents::session::{ChatSession, Effect, Submit};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::transcript::Item;

fn working() -> ChatSession {
    let mut s = ChatSession::new("chat-1", "/work/w");
    s.started("run-1", RunState::Running);
    s
}

fn flushes(effects: &[Effect]) -> Vec<(&str, &str)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::SendFollowUp { message_id, params } => {
                Some((message_id.as_str(), params.text.as_str()))
            }
            Effect::CancelRun { .. } => None,
        })
        .collect()
}

#[test]
fn chat_004_two_messages_while_working_are_queued_in_order_and_not_sent() {
    let mut s = working();
    assert_eq!(
        s.submit("c1", "first"),
        Submit::Queued {
            card_id: "c1".into()
        }
    );
    assert_eq!(
        s.submit("c2", "second"),
        Submit::Queued {
            card_id: "c2".into()
        }
    );
    let texts: Vec<&str> = s.composer.cards().iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, vec!["first", "second"]);
    assert!(
        !s.transcript
            .items
            .iter()
            .any(|i| matches!(i, Item::User(_))),
        "queued cards are not user turns yet"
    );
    assert_eq!(s.status, ChatStatus::Working);
}

#[test]
fn chat_004_turn_end_sends_one_follow_up_with_texts_joined_in_order() {
    let mut s = working();
    s.submit("c1", "first");
    s.submit("c2", "second");
    assert!(s.apply_event(&state(1, "running")).is_empty());
    let effects = s.apply_event(&state(2, "succeeded"));
    let sent = flushes(&effects);
    assert_eq!(sent.len(), 1, "exactly one follow-up");
    assert_eq!(
        sent[0].1,
        "Queued #1\n\nfirst\n\n---\n\nQueued #2\n\nsecond"
    );
    assert!(s.composer.cards().is_empty());
    // run_finished after the state change does not flush again.
    assert!(s.apply_event(&finished(3, "succeeded", None)).is_empty());
    let turns: Vec<&str> = s
        .transcript
        .items
        .iter()
        .filter_map(|i| match i {
            Item::User(u) => Some(u.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(turns.len(), 1);
    assert_eq!(s.status, ChatStatus::Working);
}

#[test]
fn chat_004_texts_are_joined_byte_for_byte() {
    let a = "  line with trailing space \r\n";
    let b = "日本語 🚀\t\ttabs";
    let joined = join_queued(&[a, b]);
    assert_eq!(
        joined,
        format!("Queued #1\n\n{a}\n\n---\n\nQueued #2\n\n{b}")
    );
    assert_eq!(
        join_queued(&["only"]),
        "only",
        "a single card is sent as it is"
    );
    assert_eq!(join_queued(&[]), "");
}

#[test]
fn chat_004_deleted_card_is_never_sent() {
    let mut s = working();
    s.submit("c1", "keep one");
    s.submit("c2", "drop me");
    s.submit("c3", "keep two");
    assert!(s.delete_card("c2"));
    assert!(!s.delete_card("c2"));
    let effects = s.apply_event(&state(1, "succeeded"));
    let sent = flushes(&effects);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].1.contains("drop me"));
    assert_eq!(
        sent[0].1,
        "Queued #1\n\nkeep one\n\n---\n\nQueued #2\n\nkeep two"
    );
}

#[test]
fn chat_004_failed_run_does_not_flush_the_queue() {
    let mut s = working();
    s.submit("c1", "later");
    assert!(s.apply_event(&state(1, "failed")).is_empty());
    assert_eq!(s.composer.cards().len(), 1);
}

#[test]
fn chat_004_take_batch_empties_the_queue_once() {
    let mut c = Composer::new();
    c.queue("a", "x");
    c.queue("b", "y");
    let batch = c.take_batch().unwrap();
    assert_eq!(batch.card_ids, vec!["a", "b"]);
    assert!(c.take_batch().is_none());
}

#[test]
fn chat_007_answer_params_are_send_message_kind_answer() {
    let p = answer_params("run-9", "sqlite");
    assert_eq!(
        (p.run.as_str(), p.text.as_str(), p.kind),
        ("run-9", "sqlite", Some(MessageKind::Answer))
    );
}

#[test]
fn chat_012_delete_drops_queued_cards_then_cancels_the_run() {
    let mut s = working();
    s.submit("c1", "queued");
    let effects = s.delete();
    assert!(s.composer.cards().is_empty());
    assert_eq!(
        effects,
        vec![Effect::CancelRun {
            run: "run-1".into()
        }]
    );
}

#[test]
fn chat_016_compact_is_a_command_only_when_bare() {
    for text in ["/compact", "/COMPACT", "/Compact  \n"] {
        assert_eq!(
            parse_slash(text),
            SlashParse::Command(SlashCommand::Compact),
            "{text:?}"
        );
    }
    for text in [
        " /compact",
        "/compact now",
        "/compacted",
        "compact",
        "hello /compact",
    ] {
        assert_eq!(parse_slash(text), SlashParse::Plain, "{text:?}");
    }
}

#[test]
fn chat_016_new_command_starts_a_new_chat_and_sends_nothing_to_the_old_run() {
    assert_eq!(parse_slash("/NEW"), SlashParse::Command(SlashCommand::New));
    assert_eq!(
        parse_slash("/new extra"),
        SlashParse::TakesNoArguments("new".into())
    );
    let mut s = working();
    s.status = ChatStatus::Done;
    assert_eq!(s.submit("x", "/new"), Submit::Command(SlashCommand::New));
    assert!(
        s.transcript.items.is_empty(),
        "no user turn, nothing sent to the old run"
    );
    assert!(s.composer.cards().is_empty());
    assert!(matches!(s.submit("y", "/new extra"), Submit::Refused(_)));
}

#[test]
fn chat_016_commands_are_not_queued_while_working() {
    let mut s = working();
    assert_eq!(
        s.submit("x", "/compact"),
        Submit::Command(SlashCommand::Compact)
    );
    assert!(s.composer.cards().is_empty());
    assert_eq!(s.submit("y", "   "), Submit::Ignored);
}
