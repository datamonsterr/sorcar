//! SO daemon health, low-headroom warnings and exhausted harnesses (ACCT-008, ACCT-013).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use so_core::proto::{AccountView, HarnessesView, StatusResult};
use so_core::{Harness, HeadroomStatus};

use super::labels::reset_label;
use super::rows::{HeadroomSummary, cooldown_label};

/// How the status bar shows the SO daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// A daemon answered.
    pub connected: bool,
    /// Text for the bar: `SO connected · 2 active runs` or `SO unavailable`.
    pub label: String,
    /// Active runs, when connected.
    pub active_runs: u32,
    /// Daemon version, when connected.
    pub version: Option<String>,
    /// `restart SO daemon: <stale_reason>` when the daemon runs old code.
    pub warning: Option<String>,
}

/// The daemon part of the status bar. `None` means no daemon answered and `connect_or_spawn`
/// failed (ACCT-013).
pub fn daemon_status(status: Option<&StatusResult>) -> DaemonStatus {
    let Some(s) = status else {
        return DaemonStatus {
            connected: false,
            label: "SO unavailable".into(),
            active_runs: 0,
            version: None,
            warning: None,
        };
    };
    let runs = match s.active_runs {
        1 => "1 active run".to_string(),
        n => format!("{n} active runs"),
    };
    DaemonStatus {
        connected: true,
        label: format!("SO connected · {runs}"),
        active_runs: s.active_runs,
        version: Some(s.version.clone()),
        warning: s.stale.then(|| match &s.stale_reason {
            Some(r) => format!("restart SO daemon: {r}"),
            None => "restart SO daemon".to_string(),
        }),
    }
}

/// An account that needs attention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountWarning {
    /// Account name.
    pub account: String,
    /// `Low` or `Exhausted`.
    pub status: HeadroomStatus,
    /// Lowest remaining percentage of its windows.
    pub remaining: Option<f64>,
    /// Show the warning marker.
    pub marker: bool,
}

/// A harness whose every account is exhausted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessExhausted {
    /// The harness.
    pub harness: Harness,
    /// Earliest time any of its accounts recovers.
    pub earliest_reset: Option<DateTime<Utc>>,
    /// Countdown to it, for example `2h 10m`.
    pub reset_label: Option<String>,
}

/// Everything the status bar shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusBar {
    /// Daemon health.
    pub daemon: DaemonStatus,
    /// Low or exhausted accounts.
    pub warnings: Vec<AccountWarning>,
    /// Harnesses with every account exhausted.
    pub exhausted_harnesses: Vec<HarnessExhausted>,
}

fn summaries(a: &AccountView) -> Vec<HeadroomSummary> {
    a.headroom
        .iter()
        .map(HeadroomSummary::from_headroom)
        .collect()
}

fn account_status(a: &AccountView, low_pct: f64) -> (HeadroomStatus, Option<f64>) {
    let rows = summaries(a);
    let exhausted = !rows.is_empty()
        && rows
            .iter()
            .all(|h| h.effective_status(low_pct) == HeadroomStatus::Exhausted);
    let any_low = rows
        .iter()
        .any(|h| h.effective_status(low_pct) == HeadroomStatus::Low);
    let remaining = rows
        .iter()
        .filter_map(HeadroomSummary::min_remaining)
        .fold(None, |acc: Option<f64>, v| {
            Some(acc.map_or(v, |x| x.min(v)))
        });
    let status = if exhausted {
        HeadroomStatus::Exhausted
    } else if any_low {
        HeadroomStatus::Low
    } else {
        HeadroomStatus::Ok
    };
    (status, remaining)
}

/// When an exhausted account is usable again: the latest reset over its exhausted pools
/// (every pool must recover), or the end of a cooldown flag if that is later.
fn recovery(a: &AccountView, low_pct: f64, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let pools = summaries(a)
        .into_iter()
        .filter(|h| h.effective_status(low_pct) == HeadroomStatus::Exhausted)
        .filter_map(|h| h.recovers_at())
        .min();
    let flags = a
        .flags
        .iter()
        .flatten()
        .filter(|f| f.until > now)
        .map(|f| f.until)
        .max();
    pools.into_iter().chain(flags).max()
}

/// Earliest reset among the accounts of `harness` that are out of headroom (or flagged):
/// the time the chat's "usage limit" notice shows (CHAT-015 line 2).
pub fn earliest_reset_for_harness(
    view: &HarnessesView,
    harness: Harness,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    view.accounts
        .iter()
        .filter(|a| a.harness == harness)
        .filter_map(|a| recovery(a, super::rows::DEFAULT_LOW_PCT, now))
        .min()
}

/// Computes the status bar (ACCT-008, ACCT-013). `low_pct` is SO's `low_pct` (15 by default).
pub fn status_bar(
    status: Option<&StatusResult>,
    harnesses: Option<&HarnessesView>,
    low_pct: f64,
    now: DateTime<Utc>,
) -> StatusBar {
    let mut warnings = Vec::new();
    let mut exhausted_harnesses = Vec::new();
    if let Some(view) = harnesses {
        for a in &view.accounts {
            let (s, remaining) = account_status(a, low_pct);
            if matches!(s, HeadroomStatus::Low | HeadroomStatus::Exhausted) {
                warnings.push(AccountWarning {
                    account: a.name.clone(),
                    status: s,
                    remaining,
                    marker: true,
                });
            }
        }
        let mut seen: Vec<Harness> = Vec::new();
        for a in &view.accounts {
            if seen.contains(&a.harness) {
                continue;
            }
            seen.push(a.harness);
            let all: Vec<&AccountView> = view
                .accounts
                .iter()
                .filter(|x| x.harness == a.harness)
                .collect();
            if all
                .iter()
                .all(|x| account_status(x, low_pct).0 == HeadroomStatus::Exhausted)
            {
                let earliest = all.iter().filter_map(|x| recovery(x, low_pct, now)).min();
                exhausted_harnesses.push(HarnessExhausted {
                    harness: a.harness,
                    earliest_reset: earliest,
                    reset_label: earliest.map(|t| reset_label(300, Some(t), now)),
                });
            }
        }
    }
    StatusBar {
        daemon: daemon_status(status),
        warnings,
        exhausted_harnesses,
    }
}

/// Re-export for callers that only need the cooldown text of flags.
pub fn flags_label(a: &AccountView, now: DateTime<Utc>) -> Option<String> {
    a.flags.as_deref().and_then(|f| cooldown_label(f, now))
}
