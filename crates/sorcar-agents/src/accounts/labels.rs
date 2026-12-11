//! Reset countdown labels (ACCT-007).
//!
//! Ported from Orca's `rate-limit-window-label.ts` (`formatRateLimitWindowChipLabel`,
//! `formatWindowLabel`) and `rate-limit-reset-format.ts` (`formatResetDuration`,
//! `validResetAt`).

use chrono::{DateTime, Utc};

/// Largest time value (ms since epoch) a JS `Date` represents; larger resets are invalid.
const MAX_VALID_MS: f64 = 8.64e15;

/// Window length as a short label: `10080 → wk`, `300 → 5h`, `60 → 1h`, `<60 → 45m`,
/// whole weeks `Nwk`, whole days `Nd`, whole hours `Nh`, otherwise minutes.
pub fn window_label(window_minutes: u64) -> String {
    match window_minutes {
        10080 => "wk".into(),
        300 => "5h".into(),
        60 => "1h".into(),
        m if m < 60 => format!("{m}m"),
        m if m % (60 * 24 * 7) == 0 => format!("{}wk", m / (60 * 24 * 7)),
        m if m % (60 * 24) == 0 => format!("{}d", m / (60 * 24)),
        m if m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}m"),
    }
}

/// Time until a reset, floored to whole units: `47m`, `3h 30m`, `6d 7h`; `now` when it is
/// zero or past.
pub fn format_reset_duration(ms: f64) -> String {
    if ms.is_nan() || ms <= 0.0 {
        return "now".into();
    }
    let total_mins = (ms / 60_000.0).floor() as u64;
    if total_mins < 60 {
        return format!("{total_mins}m");
    }
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours >= 24 {
        let (days, rem) = (hours / 24, hours % 24);
        return if rem > 0 {
            format!("{days}d {rem}h")
        } else {
            format!("{days}d")
        };
    }
    if mins > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{hours}h")
    }
}

/// The reset time when it is a representable time (finite, within the `Date` range).
pub fn valid_reset_at(resets_at_ms: Option<f64>) -> Option<f64> {
    resets_at_ms.filter(|ms| ms.is_finite() && ms.abs() <= MAX_VALID_MS)
}

/// Chip label of a usage window: the countdown to a known reset (`3h 30m`, `now` when past or
/// epoch 0), else the window length (`5h`, `wk`) when the reset is missing or invalid.
pub fn reset_chip_label(window_minutes: u64, resets_at_ms: Option<f64>, now_ms: f64) -> String {
    match valid_reset_at(resets_at_ms) {
        Some(at) => format_reset_duration(at - now_ms),
        None => window_label(window_minutes),
    }
}

/// [`reset_chip_label`] for a typed reset time.
pub fn reset_label(
    window_minutes: u64,
    resets_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> String {
    reset_chip_label(
        window_minutes,
        resets_at.map(|t| t.timestamp_millis() as f64),
        now.timestamp_millis() as f64,
    )
}
