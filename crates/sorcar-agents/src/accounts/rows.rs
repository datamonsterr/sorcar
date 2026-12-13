//! The accounts view model built from SO's `list_harnesses` (ACCT-001, ACCT-006, CHAT-009).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use so_core::proto::{AccountFlag, AccountView, HarnessesView, SignInState};
use so_core::{Choice, Harness, Headroom, HeadroomStatus};

use super::labels::reset_label;

/// SO's default `low_pct` (SPEC 6.2): below this remaining percentage an account is low.
pub const DEFAULT_LOW_PCT: f64 = 15.0;

/// Headroom of one pool of an account, as plain data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadroomSummary {
    /// Pool name (`default` for most harnesses).
    pub pool: String,
    /// SO's status for the pool.
    pub status: HeadroomStatus,
    /// Percent of the 5-hour window left.
    pub five_hour_remaining: Option<f64>,
    /// When the 5-hour window resets.
    pub five_hour_resets_at: Option<DateTime<Utc>>,
    /// Percent of the weekly window left.
    pub weekly_remaining: Option<f64>,
    /// When the weekly window resets.
    pub weekly_resets_at: Option<DateTime<Utc>>,
}

impl HeadroomSummary {
    /// From SO's headroom record.
    pub fn from_headroom(h: &Headroom) -> Self {
        Self {
            pool: h.pool.clone(),
            status: h.status,
            five_hour_remaining: h.five_hour_remaining_pct,
            five_hour_resets_at: h.five_hour_resets_at,
            weekly_remaining: h.weekly_remaining_pct,
            weekly_resets_at: h.weekly_resets_at,
        }
    }

    /// Parses SO's brief headroom text, for example `exhausted 5h80 wk60` or
    /// `gemini:ok 5h90; claude:low wk10` (`pool:` prefix unless the pool is `default`, one
    /// entry per pool separated by `; `). Entries it cannot read are skipped.
    pub fn parse_short(text: &str) -> Vec<Self> {
        text.split(';')
            .filter_map(|part| Self::parse_one(part.trim()))
            .collect()
    }

    fn parse_one(part: &str) -> Option<Self> {
        let mut tokens = part.split_whitespace();
        let first = tokens.next()?;
        let (pool, status_text) = first.split_once(':').unwrap_or(("default", first));
        let status = match status_text {
            "ok" => HeadroomStatus::Ok,
            "low" => HeadroomStatus::Low,
            "exhausted" => HeadroomStatus::Exhausted,
            "unknown" => HeadroomStatus::Unknown,
            _ => return None,
        };
        let mut s = Self {
            pool: pool.to_string(),
            status,
            five_hour_remaining: None,
            five_hour_resets_at: None,
            weekly_remaining: None,
            weekly_resets_at: None,
        };
        for t in tokens {
            if let Some(v) = t.strip_prefix("5h").and_then(|v| v.parse().ok()) {
                s.five_hour_remaining = Some(v);
            } else if let Some(v) = t.strip_prefix("wk").and_then(|v| v.parse().ok()) {
                s.weekly_remaining = Some(v);
            }
        }
        Some(s)
    }

    /// Lowest remaining percentage of the two windows.
    pub fn min_remaining(&self) -> Option<f64> {
        match (self.five_hour_remaining, self.weekly_remaining) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Status with `low_pct` applied: exhausted when SO says so or a window has nothing
    /// left; low when SO says so or a window is below `low_pct`; otherwise SO's status.
    pub fn effective_status(&self, low_pct: f64) -> HeadroomStatus {
        if self.status == HeadroomStatus::Exhausted
            || self.min_remaining().is_some_and(|p| p <= 0.0)
        {
            return HeadroomStatus::Exhausted;
        }
        if self.status == HeadroomStatus::Low || self.min_remaining().is_some_and(|p| p < low_pct) {
            return HeadroomStatus::Low;
        }
        self.status
    }

    /// When this pool recovers: the weekly reset if the weekly window is spent, else the
    /// 5-hour reset (the longer window decides, as in SO).
    pub fn recovers_at(&self) -> Option<DateTime<Utc>> {
        if self.weekly_remaining.is_some_and(|p| p <= 0.0) {
            self.weekly_resets_at.or(self.five_hour_resets_at)
        } else {
            self.five_hour_resets_at.or(self.weekly_resets_at)
        }
    }
}

fn severity(s: HeadroomStatus) -> u8 {
    match s {
        HeadroomStatus::Exhausted => 3,
        HeadroomStatus::Low => 2,
        HeadroomStatus::Ok => 1,
        HeadroomStatus::Unknown => 0,
    }
}

/// One row of the accounts list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountRow {
    /// Machine holding the login, when synchronized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Account name.
    pub name: String,
    /// Harness of the account.
    pub harness: Harness,
    /// Sign-in state; `SignedOut` shows a Sign in action.
    pub signed_in: SignInState,
    /// Show the Sign in action.
    pub needs_sign_in: bool,
    /// Load as `active/cap`, for example `1/1`.
    pub load: String,
    /// Runs holding a slot.
    pub active_runs: u32,
    /// Slot cap.
    pub cap: u32,
    /// Kept for the orchestrator, not offered to auto routing.
    pub reserved: bool,
    /// The account is disabled.
    pub disabled: bool,
    /// Per-pool headroom.
    pub headroom: Vec<HeadroomSummary>,
    /// Lowest 5-hour remaining percentage over the pools.
    pub five_hour_remaining: Option<f64>,
    /// Lowest weekly remaining percentage over the pools.
    pub weekly_remaining: Option<f64>,
    /// Worst effective status over the pools (see [`HeadroomSummary::effective_status`]).
    pub status: HeadroomStatus,
    /// Show the warning marker (status low).
    pub warning: bool,
    /// Countdown to the earliest 5-hour reset, for example `3h 30m`.
    pub five_hour_reset: Option<String>,
    /// `cooldown until <t>` while a flag is active (ACCT-006).
    pub cooldown: Option<String>,
    /// SO could not inspect the account.
    pub error: Option<String>,
}

fn min_opt(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().fold(None, |acc: Option<f64>, v| {
        Some(acc.map_or(v, |a| a.min(v)))
    })
}

/// `cooldown until <t>` for the flags still active at `now`, or `None` (ACCT-006). `t` is
/// `YYYY-MM-DD HH:MM UTC`; a flag on one pool names the pool.
pub fn cooldown_label(flags: &[AccountFlag], now: DateTime<Utc>) -> Option<String> {
    let parts: Vec<String> = flags
        .iter()
        .filter(|f| f.until > now)
        .map(|f| {
            let t = f.until.format("%Y-%m-%d %H:%M UTC");
            match &f.pool {
                Some(p) => format!("cooldown until {t} ({p})"),
                None => format!("cooldown until {t}"),
            }
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

impl AccountRow {
    /// Builds a row from SO's account view.
    pub fn from_view(a: &AccountView, now: DateTime<Utc>, low_pct: f64) -> Self {
        let headroom: Vec<HeadroomSummary> = a
            .headroom
            .iter()
            .map(HeadroomSummary::from_headroom)
            .collect();
        let status = headroom
            .iter()
            .map(|h| h.effective_status(low_pct))
            .max_by_key(|s| severity(*s))
            .unwrap_or(HeadroomStatus::Unknown);
        let earliest_5h = headroom.iter().filter_map(|h| h.five_hour_resets_at).min();
        Self {
            name: a.name.clone(),
            holder: a.holder.clone(),
            harness: a.harness,
            signed_in: a.signed_in,
            needs_sign_in: a.signed_in == SignInState::SignedOut,
            load: format!("{}/{}", a.active_runs, a.cap),
            active_runs: a.active_runs,
            cap: a.cap,
            reserved: a.reserved,
            disabled: !a.enabled,
            five_hour_remaining: min_opt(headroom.iter().map(|h| h.five_hour_remaining)),
            weekly_remaining: min_opt(headroom.iter().map(|h| h.weekly_remaining)),
            warning: status == HeadroomStatus::Low,
            five_hour_reset: earliest_5h.map(|t| reset_label(300, Some(t), now)),
            cooldown: a.flags.as_deref().and_then(|f| cooldown_label(f, now)),
            error: a.error.clone(),
            headroom,
            status,
        }
    }
}

/// The accounts list and the model catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountsView {
    /// One row per SO account, in SO's order.
    pub rows: Vec<AccountRow>,
    /// Model choice ids (`harness/model[/effort]`) from SO's catalog.
    pub choices: Vec<String>,
    /// The daemon runs old code; show the restart warning.
    pub stale: bool,
    /// What to do about it.
    pub stale_reason: Option<String>,
}

/// Builds the accounts view from `list_harnesses` (ACCT-001).
pub fn build_accounts_view(view: &HarnessesView, now: DateTime<Utc>, low_pct: f64) -> AccountsView {
    AccountsView {
        rows: view
            .accounts
            .iter()
            .map(|a| AccountRow::from_view(a, now, low_pct))
            .collect(),
        choices: view.choices.iter().map(Choice::id).collect(),
        stale: view.stale,
        stale_reason: view.stale_reason.clone(),
    }
}

/// The model choices SO's catalog offers for a harness (CHAT-009 line 3).
pub fn choices_for_harness(view: &HarnessesView, harness: Harness) -> Vec<&Choice> {
    view.choices
        .iter()
        .filter(|c| c.harness == harness)
        .collect()
}
