//! Accounts view model, labels, status bar, names and CLI detection:
//! ACCT-001/002/006/007/008/012/013.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use chrono::Duration;
use common::*;
use so_core::proto::{AccountFlag, SignInState, StatusResult};
use so_core::{Harness, HeadroomStatus};
use sorcar_agents::accounts::{
    CliStatus, HeadroomSummary, NAME_RULE, build_accounts_view, check_account_name, cooldown_label,
    daemon_status, detect_cli, next_account_name, reset_chip_label, reset_label, shadows_command,
    status_bar, window_label,
};

const HOUR_MS: f64 = 3_600_000.0;
const NOW_MS: f64 = 1_765_000_000_000.0;

#[test]
fn acct_001_rows_show_load_reserved_disabled_and_sign_in() {
    let a = account("codex-a", Harness::Codex, 1, 1);
    let mut b = account("codex-b", Harness::Codex, 0, 2);
    b.reserved = true;
    let mut c = account("claude-a", Harness::Claude, 0, 2);
    c.enabled = false;
    c.signed_in = SignInState::SignedOut;
    let view = build_accounts_view(&harnesses(vec![a, b, c]), now(), 15.0);
    assert_eq!(view.rows.len(), 3);
    assert_eq!(view.rows[0].load, "1/1");
    assert!(!view.rows[0].reserved && !view.rows[0].disabled);
    assert!(view.rows[1].reserved);
    assert_eq!(view.rows[1].load, "0/2");
    assert!(view.rows[2].disabled);
    assert!(view.rows[2].needs_sign_in);
}

#[test]
fn acct_001_headroom_exhausted_5h80_wk60_as_data() {
    let mut oc = account("oc-a", Harness::Opencode, 0, 2);
    oc.headroom = vec![headroom(
        "oc-a",
        HeadroomStatus::Exhausted,
        Some(80.0),
        None,
        Some(60.0),
        None,
    )];
    let view = build_accounts_view(&harnesses(vec![oc]), now(), 15.0);
    let row = &view.rows[0];
    assert_eq!(row.five_hour_remaining, Some(80.0));
    assert_eq!(row.weekly_remaining, Some(60.0));
    assert_eq!(row.status, HeadroomStatus::Exhausted);

    let parsed = HeadroomSummary::parse_short("exhausted 5h80 wk60");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].status, HeadroomStatus::Exhausted);
    assert_eq!(parsed[0].five_hour_remaining, Some(80.0));
    assert_eq!(parsed[0].weekly_remaining, Some(60.0));
    let pools = HeadroomSummary::parse_short("gemini:ok 5h90; claude:low wk10");
    assert_eq!(pools.len(), 2);
    assert_eq!(pools[1].pool, "claude");
    assert_eq!(pools[1].weekly_remaining, Some(10.0));
}

#[test]
fn acct_002_new_name_is_the_lowest_free_number() {
    let none = |_: &str| false;
    assert_eq!(
        next_account_name(Harness::Codex, &[], &none).as_deref(),
        Some("codex-1")
    );
    assert_eq!(
        next_account_name(Harness::Codex, &["codex-1", "codex-3"], &none).as_deref(),
        Some("codex-2")
    );
    let shadow_2 = |n: &str| n == "codex-2";
    assert_eq!(
        next_account_name(Harness::Codex, &["codex-1", "codex-3"], &shadow_2).as_deref(),
        Some("codex-4")
    );
    assert_eq!(
        next_account_name(Harness::Claude, &["codex-1"], &none).as_deref(),
        Some("claude-1")
    );
}

#[test]
fn acct_002_invalid_name_cites_the_rule() {
    let err = check_account_name("Codex_1").unwrap_err();
    assert!(err.to_string().contains(NAME_RULE), "{err}");
    assert_eq!(NAME_RULE, "^[a-z][a-z0-9-]{1,31}$");
    for bad in ["a", "1abc", "has space", "-x", &"a".repeat(33)] {
        assert!(check_account_name(bad).is_err(), "{bad}");
    }
    for good in ["codex-1", "ab", &"a".repeat(32)] {
        assert!(check_account_name(good).is_ok(), "{good}");
    }
}

#[test]
fn acct_002_names_that_shadow_a_binary_are_refused() {
    for reserved in ["claude", "codex", "agy", "opencode", "so"] {
        assert!(check_account_name(reserved).is_err(), "{reserved}");
    }
    let dir = std::env::temp_dir().join("sorcar-agents-bin");
    let path = std::env::join_paths([&dir]).unwrap();
    let tool = dir.join(if cfg!(windows) {
        "mytool.exe"
    } else {
        "mytool"
    });
    let exists = move |p: &Path| p == tool;
    assert!(shadows_command("mytool", &path, &exists));
    assert!(!shadows_command("other", &path, &exists));
}

#[test]
fn acct_006_row_shows_cooldown_until_for_an_active_flag() {
    let until = now() + Duration::hours(2);
    let flags = vec![
        AccountFlag {
            pool: None,
            until,
            reason: Some("manual".into()),
        },
        AccountFlag {
            pool: None,
            until: now() - Duration::hours(1),
            reason: None,
        },
    ];
    let label = cooldown_label(&flags, now()).unwrap();
    assert_eq!(
        label,
        format!("cooldown until {}", until.format("%Y-%m-%d %H:%M UTC"))
    );

    let mut a = account("codex-acc1", Harness::Codex, 0, 2);
    a.flags = Some(flags);
    let row = &build_accounts_view(&harnesses(vec![a]), now(), 15.0).rows[0];
    assert_eq!(row.cooldown.as_deref(), Some(label.as_str()));
}

#[test]
fn acct_006_cleared_or_expired_flag_shows_no_cooldown() {
    let mut a = account("codex-acc1", Harness::Codex, 0, 2);
    a.flags = Some(vec![]);
    assert_eq!(
        build_accounts_view(&harnesses(vec![a.clone()]), now(), 15.0).rows[0].cooldown,
        None
    );
    a.flags = Some(vec![AccountFlag {
        pool: None,
        until: now() - Duration::minutes(1),
        reason: None,
    }]);
    assert_eq!(
        build_accounts_view(&harnesses(vec![a]), now(), 15.0).rows[0].cooldown,
        None
    );
}

#[test]
fn acct_007_labels_three_and_a_half_hours() {
    assert_eq!(
        reset_chip_label(300, Some(NOW_MS + 3.5 * HOUR_MS), NOW_MS),
        "3h 30m"
    );
    assert_eq!(
        reset_label(300, Some(now() + Duration::minutes(210)), now()),
        "3h 30m"
    );
}

#[test]
fn acct_007_past_or_epoch_zero_reset_reads_now() {
    assert_eq!(reset_chip_label(300, Some(NOW_MS - 1.0), NOW_MS), "now");
    assert_eq!(reset_chip_label(300, Some(0.0), NOW_MS), "now");
    assert_eq!(
        reset_label(300, Some(now() - Duration::hours(1)), now()),
        "now"
    );
}

#[test]
fn acct_007_invalid_reset_falls_back_to_the_window_length() {
    let invalid = [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(8.64e15 + 1.0),
    ];
    for r in invalid {
        assert_eq!(reset_chip_label(300, r, NOW_MS), "5h", "{r:?}");
        assert_eq!(reset_chip_label(10080, r, NOW_MS), "wk", "{r:?}");
    }
    assert_eq!(reset_label(300, None, now()), "5h");
}

#[test]
fn acct_007_duration_units_floor_and_window_labels() {
    assert_eq!(
        reset_chip_label(300, Some(NOW_MS + 47.9 * 60_000.0), NOW_MS),
        "47m"
    );
    assert_eq!(
        reset_chip_label(300, Some(NOW_MS + 2.0 * HOUR_MS), NOW_MS),
        "2h"
    );
    assert_eq!(
        reset_chip_label(300, Some(NOW_MS + 151.0 * HOUR_MS), NOW_MS),
        "6d 7h"
    );
    assert_eq!(
        reset_chip_label(300, Some(NOW_MS + 48.0 * HOUR_MS), NOW_MS),
        "2d"
    );
    for (m, label) in [
        (60, "1h"),
        (45, "45m"),
        (1440, "1d"),
        (20160, "2wk"),
        (180, "3h"),
        (90, "90m"),
    ] {
        assert_eq!(window_label(m), label);
    }
}

#[test]
fn acct_008_account_at_12_percent_is_low_with_a_warning_marker() {
    let mut a = account("codex-a", Harness::Codex, 0, 2);
    a.headroom = vec![headroom(
        "codex-a",
        HeadroomStatus::Ok,
        Some(12.0),
        None,
        Some(70.0),
        None,
    )];
    let healthy = {
        let mut h = account("codex-b", Harness::Codex, 0, 2);
        h.headroom = vec![headroom(
            "codex-b",
            HeadroomStatus::Ok,
            Some(80.0),
            None,
            Some(70.0),
            None,
        )];
        h
    };
    let view = harnesses(vec![a, healthy]);
    let bar = status_bar(None, Some(&view), 15.0, now());
    assert_eq!(bar.warnings.len(), 1);
    assert_eq!(bar.warnings[0].account, "codex-a");
    assert_eq!(bar.warnings[0].status, HeadroomStatus::Low);
    assert!(bar.warnings[0].marker);
    let rows = build_accounts_view(&view, now(), 15.0).rows;
    assert_eq!(rows[0].status, HeadroomStatus::Low);
    assert!(rows[0].warning && !rows[1].warning);
    // With a lower threshold the same account is fine.
    assert!(
        status_bar(None, Some(&view), 10.0, now())
            .warnings
            .is_empty()
    );
}

#[test]
fn acct_008_all_accounts_exhausted_shows_harness_with_earliest_reset() {
    let early = now() + Duration::minutes(130);
    let late = now() + Duration::hours(20);
    let mut a = account("codex-a", Harness::Codex, 0, 2);
    a.headroom = vec![headroom(
        "codex-a",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(late),
        Some(50.0),
        None,
    )];
    let mut b = account("codex-b", Harness::Codex, 0, 2);
    b.headroom = vec![headroom(
        "codex-b",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(early),
        Some(50.0),
        None,
    )];
    let mut c = account("claude-a", Harness::Claude, 0, 2);
    c.headroom = vec![headroom(
        "claude-a",
        HeadroomStatus::Ok,
        Some(90.0),
        None,
        None,
        None,
    )];
    let bar = status_bar(None, Some(&harnesses(vec![a, b, c])), 15.0, now());
    assert_eq!(bar.exhausted_harnesses.len(), 1);
    let h = &bar.exhausted_harnesses[0];
    assert_eq!(h.harness, Harness::Codex);
    assert_eq!(h.earliest_reset, Some(early));
    assert_eq!(h.reset_label.as_deref(), Some("2h 10m"));
}

#[test]
fn acct_008_one_healthy_account_keeps_the_harness_available() {
    let mut a = account("codex-a", Harness::Codex, 0, 2);
    a.headroom = vec![headroom(
        "codex-a",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(now()),
        None,
        None,
    )];
    let b = account("codex-b", Harness::Codex, 0, 2);
    let bar = status_bar(None, Some(&harnesses(vec![a, b])), 15.0, now());
    assert!(bar.exhausted_harnesses.is_empty());
}

fn status(active: u32, stale: bool, reason: Option<&str>) -> StatusResult {
    StatusResult {
        pid: 1,
        version: "0.9.0".into(),
        uptime_s: 10,
        sessions: 1,
        active_runs: active,
        build_id: None,
        stale,
        stale_reason: reason.map(String::from),
    }
}

#[test]
fn acct_013_connected_shows_active_runs() {
    let d = daemon_status(Some(&status(2, false, None)));
    assert!(d.connected);
    assert_eq!(d.active_runs, 2);
    assert!(
        d.label.contains("SO connected") && d.label.contains("2 active runs"),
        "{}",
        d.label
    );
    assert_eq!(d.warning, None);
    assert!(
        daemon_status(Some(&status(1, false, None)))
            .label
            .contains("1 active run")
    );
}

#[test]
fn acct_013_stale_daemon_warns_with_the_reason() {
    let d = daemon_status(Some(&status(
        0,
        true,
        Some("so was upgraded; run `so daemon restart`"),
    )));
    let w = d.warning.unwrap();
    assert!(w.contains("restart SO daemon"), "{w}");
    assert!(w.contains("so was upgraded"), "{w}");
    assert!(d.connected);
}

#[test]
fn acct_013_no_daemon_reads_so_unavailable() {
    let d = daemon_status(None);
    assert!(!d.connected);
    assert_eq!(d.label, "SO unavailable");
    let bar = status_bar(None, None, 15.0, now());
    assert_eq!(bar.daemon.label, "SO unavailable");
}

fn on_path(dir: &Path, file: &str) -> impl Fn(&Path) -> bool + use<> {
    let full = dir.join(if cfg!(windows) {
        format!("{file}.exe")
    } else {
        file.to_string()
    });
    move |p: &Path| p == full
}

#[test]
fn acct_012_agent_missing_from_path_is_missing_without_a_warning() {
    let empty = std::env::temp_dir().join("sorcar-agents-empty");
    let path = std::env::join_paths([&empty]).unwrap();
    let probe = detect_cli("codex", None, &path, &std::env::temp_dir(), &|_| false);
    assert_eq!(probe.status, CliStatus::Missing);
    assert!(!probe.warn);
    assert_eq!(probe.path, None);
    // An empty PATH too.
    let probe = detect_cli(
        "codex",
        None,
        &OsString::new(),
        &std::env::temp_dir(),
        &|_| false,
    );
    assert_eq!((probe.status, probe.warn), (CliStatus::Missing, false));
}

#[test]
fn acct_012_bare_name_on_path_is_installed() {
    let bin = std::env::temp_dir().join("sorcar-agents-bin2");
    let path = std::env::join_paths([std::env::temp_dir().join("elsewhere"), bin.clone()]).unwrap();
    let probe = detect_cli(
        "codex",
        None,
        &path,
        &std::env::temp_dir(),
        &on_path(&bin, "codex"),
    );
    assert_eq!(probe.status, CliStatus::Installed);
    assert!(probe.path.unwrap().starts_with(&bin));
}

#[test]
fn acct_012_relative_and_empty_path_entries_resolve_under_cwd() {
    let cwd = std::env::temp_dir().join("sorcar-agents-cwd");
    let rel = on_path(&cwd.join("bin"), "local-agent");
    let path = std::env::join_paths([PathBuf::from("bin")]).unwrap();
    assert_eq!(
        detect_cli("local-agent", None, &path, &cwd, &rel).status,
        CliStatus::Installed
    );
    let here = on_path(&cwd, "fake-agent");
    let empty_entry = if cfg!(windows) {
        OsString::from(";")
    } else {
        OsString::from(":")
    };
    assert_eq!(
        detect_cli("fake-agent", None, &empty_entry, &cwd, &here).status,
        CliStatus::Installed
    );
}

#[test]
fn acct_012_configured_absolute_command_is_installed_and_missing_one_warns() {
    let abs = std::env::temp_dir().join("agents").join("my-codex");
    let abs_str = abs.to_string_lossy().to_string();
    let seen = abs.clone();
    let exists = move |p: &Path| p == seen;
    let probe = detect_cli(
        "codex",
        Some(&abs_str),
        &OsString::new(),
        &std::env::temp_dir(),
        &exists,
    );
    assert_eq!(probe.status, CliStatus::Installed);
    assert_eq!(probe.path.as_deref(), Some(abs.as_path()));
    assert!(!probe.warn);

    let gone = detect_cli(
        "codex",
        Some(&abs_str),
        &OsString::new(),
        &std::env::temp_dir(),
        &|_| false,
    );
    assert_eq!(gone.status, CliStatus::Missing);
    assert!(gone.warn, "an explicit path that does not exist warns");
}
