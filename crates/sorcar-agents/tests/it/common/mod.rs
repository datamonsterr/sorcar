//! Shared builders for the integration tests.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use so_core::proto::{AccountView, HarnessesView, SignInState};
use so_core::{Event, EventType, Harness, Headroom, HeadroomSource, HeadroomStatus};

/// A fixed "now" for label tests.
pub(crate) fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_765_000_000, 0).unwrap()
}

/// An SO event with a given id, type and data; `ts` is `now()` plus the numeric id.
pub(crate) fn ev(id: u32, event_type: EventType, data: Value) -> Event {
    Event {
        id: format!("e{id}"),
        session_id: "s1".into(),
        run_id: Some("run-1".into()),
        ts: now() + Duration::seconds(i64::from(id)),
        event_type,
        data,
    }
}

/// `state_changed` to `to`.
pub(crate) fn state(id: u32, to: &str) -> Event {
    ev(
        id,
        EventType::StateChanged,
        json!({"from": "running", "to": to, "reason": "test"}),
    )
}

/// `run_finished` with a status and optional error kind.
pub(crate) fn finished(id: u32, status: &str, error_kind: Option<&str>) -> Event {
    ev(
        id,
        EventType::RunFinished,
        json!({"status": status, "error_kind": error_kind, "reason": "limit"}),
    )
}

/// `assistant_message` with an excerpt.
pub(crate) fn said(id: u32, text: &str) -> Event {
    ev(id, EventType::AssistantMessage, json!({ "excerpt": text }))
}

/// Headroom of the default pool.
pub(crate) fn headroom(
    account: &str,
    status: HeadroomStatus,
    five: Option<f64>,
    five_reset: Option<DateTime<Utc>>,
    weekly: Option<f64>,
    weekly_reset: Option<DateTime<Utc>>,
) -> Headroom {
    Headroom {
        account: account.into(),
        pool: "default".into(),
        five_hour_remaining_pct: five,
        five_hour_resets_at: five_reset,
        weekly_remaining_pct: weekly,
        weekly_resets_at: weekly_reset,
        status,
        source: HeadroomSource::Probe,
        observed_at: now(),
    }
}

/// An enabled, signed-in account with no headroom data.
pub(crate) fn account(name: &str, harness: Harness, active: u32, cap: u32) -> AccountView {
    AccountView {
        holder: None,
        holder_epoch: None,
        name: name.into(),
        harness,
        signed_in: SignInState::SignedIn,
        enabled: true,
        reserved: false,
        cap,
        active_runs: active,
        headroom: vec![],
        error: None,
        priority: None,
        pools: None,
        flags: None,
    }
}

/// A `list_harnesses` reply.
pub(crate) fn harnesses(accounts: Vec<AccountView>) -> HarnessesView {
    HarnessesView {
        accounts,
        ..HarnessesView::default()
    }
}
