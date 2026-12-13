//! Account behaviour that needs no SO supervisor, so it runs on every platform:
//! ACCT-003 (sign-in mapping), ACCT-004 (no credential content), ACCT-005 (typed confirmation),
//! ACCT-010 (reserved only), ACCT-011 (route preview) and ACCT-014 (import scan).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::Path;

use crate::common::*;
use serde::Serialize;
use serde_json::json;
use so_core::proto::{
    AccountLoginMode, AccountLoginStart, AccountLoginState, AccountLoginStatus, RouteResult,
    SignInState, UNAVAILABLE,
};
use so_core::{Harness, Paths};
use sorcar_agents::accounts::{
    AccountError, RoutePreview, SignInOutcome, SignInProgress, build_accounts_view,
    check_remove_confirmation, explain_unavailable, scan_homes, sign_in_outcome,
    terminal_request_for,
};
use sorcar_so::SoError;

const CANARY: &str = "sk-canary-7f3a9c1e5b2d4a60";

fn start(mode: &str) -> AccountLoginStart {
    serde_json::from_value(json!({
        "login_id": "login-1", "mode": mode,
        "command": "CLAUDE_CONFIG_DIR=/h/.claude-a claude",
        "note": "run `/login` inside the session",
        "url": null,
    }))
    .unwrap()
}

fn status(
    mode: &str,
    state: &str,
    signed_in: Option<&str>,
    exit_code: Option<i32>,
) -> SignInProgress {
    let s: AccountLoginStatus = serde_json::from_value(json!({
        "login_id": "login-1", "mode": mode, "state": state, "exit_code": exit_code,
        "output_tail": "tail", "url": "https://login.example/x", "signed_in": signed_in,
    }))
    .unwrap();
    s.into()
}

#[test]
fn acct_003_manual_login_asks_for_a_terminal_with_the_account_command() {
    let req = terminal_request_for("claude-a", &start("manual")).unwrap();
    assert_eq!(req.account, "claude-a");
    assert_eq!(req.command, "CLAUDE_CONFIG_DIR=/h/.claude-a claude");
    assert_eq!(req.note.as_deref(), Some("run `/login` inside the session"));
}

#[test]
fn acct_003_login_run_by_so_needs_no_terminal() {
    assert_eq!(terminal_request_for("codex-a", &start("running")), None);
}

#[test]
fn acct_003_progress_keeps_so_mode_state_url_and_exit_code() {
    let p = status("running", "running", Some("signed_out"), None);
    assert_eq!(p.mode, AccountLoginMode::Running);
    assert_eq!(p.state, AccountLoginState::Running);
    assert_eq!(p.signed_in, Some(SignInState::SignedOut));
    assert_eq!(p.url.as_deref(), Some("https://login.example/x"));
    assert_eq!(p.output_tail, "tail");
    assert_eq!(
        status("running", "failed", None, Some(3)).exit_code,
        Some(3)
    );
}

#[test]
fn acct_003_running_login_is_signed_in_only_after_it_exits_zero() {
    // The login process runs: not over, even when the account already shows signed in.
    assert_eq!(
        sign_in_outcome(&status("running", "running", Some("signed_in"), None)),
        None
    );
    // Exit 0 and the account is signed in.
    assert_eq!(
        sign_in_outcome(&status("running", "succeeded", Some("signed_in"), Some(0))),
        Some(SignInOutcome::SignedIn)
    );
    // Exit 0 with the sign-in state still unknown is not a failure either.
    assert_eq!(
        sign_in_outcome(&status("running", "succeeded", None, Some(0))),
        Some(SignInOutcome::SignedIn)
    );
}

#[test]
fn acct_003_exit_zero_without_credentials_and_failures_are_not_signed_in() {
    let want = |code| {
        Some(SignInOutcome::Failed {
            exit_code: code,
            output_tail: "tail".into(),
        })
    };
    assert_eq!(
        sign_in_outcome(&status("running", "succeeded", Some("signed_out"), Some(0))),
        want(Some(0))
    );
    assert_eq!(
        sign_in_outcome(&status("running", "failed", Some("signed_out"), Some(1))),
        want(Some(1))
    );
}

#[test]
fn acct_003_manual_login_polls_until_signed_in_or_the_terminal_closes() {
    // Still waiting for the auth file.
    assert_eq!(
        sign_in_outcome(&status("manual", "running", Some("signed_out"), None)),
        None
    );
    assert_eq!(
        sign_in_outcome(&status("manual", "running", None, None)),
        None
    );
    // The auth file showed up while the terminal is still open.
    assert_eq!(
        sign_in_outcome(&status("manual", "running", Some("signed_in"), None)),
        Some(SignInOutcome::SignedIn)
    );
    // The terminal closed, or SO gave up after its 15 minutes.
    assert_eq!(
        sign_in_outcome(&status("manual", "cancelled", Some("signed_out"), None)),
        Some(SignInOutcome::Cancelled)
    );
    assert_eq!(
        sign_in_outcome(&status("manual", "expired", Some("signed_out"), None)),
        Some(SignInOutcome::Expired)
    );
}

fn plant(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn scan_in(home: &Path) -> sorcar_agents::accounts::ImportScan {
    let config_dir = home.join("so-config");
    std::fs::create_dir_all(&config_dir).unwrap();
    scan_homes(&Paths { config_dir }, home, None).unwrap()
}

#[test]
fn acct_014_scan_offers_codex_and_claude_homes_without_so() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    plant(&home.join(".codex/auth.json"), "{}");
    plant(&home.join(".claude/.credentials.json"), "{}");

    let scan = scan_in(home);
    assert_eq!(scan.logins.len(), 2, "{scan:?}");
    let codex = scan.logins.iter().find(|l| l.harness == Harness::Codex);
    let claude = scan.logins.iter().find(|l| l.harness == Harness::Claude);
    assert_eq!(codex.unwrap().home, home.join(".codex"));
    assert_eq!(codex.unwrap().name, "codex-1");
    assert_eq!(claude.unwrap().home, home.join(".claude"));
    assert_eq!(claude.unwrap().name, "claude-1");
    assert!(scan.duplicates.is_empty());
    // The scan links, it copies nothing: the homes keep exactly their one file.
    assert_eq!(std::fs::read_dir(home.join(".codex")).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(home.join(".claude")).unwrap().count(), 1);
}

#[test]
fn acct_014_scan_skips_homes_that_are_not_signed_in() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    // Directories left by an install, with no credentials.
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    assert!(scan_in(home).logins.is_empty());
    // Nothing at all.
    assert!(
        scan_in(tmp.path().join("nowhere").as_path())
            .logins
            .is_empty()
    );
}

fn json_of(v: &impl Serialize) -> String {
    serde_json::to_string(v).unwrap()
}

#[test]
fn acct_004_import_scan_returns_paths_and_names_never_file_content() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let body = format!(r#"{{"access_token":"{CANARY}","tokens":{{"id_token":"{CANARY}"}}}}"#);
    plant(&home.join(".codex/auth.json"), &body);
    plant(&home.join(".claude/.credentials.json"), &body);

    let scan = scan_in(home);
    assert_eq!(scan.logins.len(), 2, "the scan found the planted homes");
    assert!(!json_of(&scan).contains(CANARY));
    assert!(!format!("{scan:?}").contains(CANARY));
    // And the scan left the credential files as they were.
    assert_eq!(
        std::fs::read_to_string(home.join(".codex/auth.json")).unwrap(),
        body
    );
}

#[test]
fn acct_004_views_and_terminal_request_never_carry_credential_content() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cred = home.join(".claude-a/.credentials.json");
    plant(&cred, &format!(r#"{{"access_token":"{CANARY}"}}"#));

    // Everything sorcar builds from SO's replies. SO's own fields (the account's `error`, the
    // login's redacted output tail) are the only free text, and they are SO's to redact.
    let mut a = account("claude-a", Harness::Claude, 0, 1);
    a.error = Some("could not inspect the account".into());
    let view = build_accounts_view(&harnesses(vec![a]), now(), 20.0);
    let req = terminal_request_for("claude-a", &start("manual")).unwrap();
    let progress = status("manual", "running", Some("signed_in"), None);
    let outcome = sign_in_outcome(&status("running", "failed", None, Some(1))).unwrap();
    let scan = scan_in(home);

    for text in [
        json_of(&view),
        json_of(&req),
        json_of(&progress),
        json_of(&outcome),
        json_of(&scan),
        format!("{view:?} {req:?} {progress:?} {outcome:?} {scan:?}"),
    ] {
        assert!(!text.contains(CANARY), "{text}");
    }
    // The only thing the account row says about the credential home is its name.
    assert!(json_of(&view).contains("claude-a"));
}

#[test]
fn acct_005_only_the_exact_account_name_confirms_a_removal() {
    assert!(check_remove_confirmation("claude-a", "claude-a").is_ok());
    for typed in [
        "",
        "claude",
        "Claude-A",
        "claude-a ",
        " claude-a",
        "claude-ab",
    ] {
        let err = check_remove_confirmation("claude-a", typed).unwrap_err();
        assert!(
            matches!(&err, AccountError::ConfirmationMismatch { expected } if expected == "claude-a"),
            "{typed:?}: {err:?}"
        );
        assert!(err.to_string().contains("nothing was removed"), "{err}");
    }
}

fn unavailable() -> SoError {
    SoError::Rpc {
        code: UNAVAILABLE,
        message: "no eligible account".into(),
    }
}

fn reserved(name: &str) -> so_core::proto::AccountView {
    let mut a = account(name, Harness::Claude, 0, 1);
    a.reserved = true;
    a
}

fn view_of(accounts: Vec<so_core::proto::AccountView>) -> sorcar_agents::accounts::AccountsView {
    build_accounts_view(&harnesses(accounts), now(), 20.0)
}

#[test]
fn acct_010_only_reserved_accounts_available_when_every_enabled_account_is_reserved() {
    let v = view_of(vec![reserved("claude-a")]);
    assert_eq!(
        explain_unavailable(&unavailable(), &v),
        "only reserved accounts available"
    );
    // A disabled account does not count as a way out.
    let mut off = account("claude-b", Harness::Claude, 0, 1);
    off.enabled = false;
    let v = view_of(vec![reserved("claude-a"), off]);
    assert_eq!(
        explain_unavailable(&unavailable(), &v),
        "only reserved accounts available"
    );
}

#[test]
fn acct_010_other_unavailable_causes_keep_so_text() {
    let usable = view_of(vec![
        reserved("claude-a"),
        account("claude-b", Harness::Claude, 0, 1),
    ]);
    assert_eq!(
        explain_unavailable(&unavailable(), &usable),
        "no eligible account"
    );
    let none = view_of(vec![]);
    assert_eq!(
        explain_unavailable(&unavailable(), &none),
        "no eligible account"
    );
    // Another error is never rewritten, even when everything is reserved.
    let invalid = SoError::Rpc {
        code: so_core::proto::INVALID_PARAMS,
        message: "bad ref".into(),
    };
    let only_reserved = view_of(vec![reserved("claude-a")]);
    assert_eq!(explain_unavailable(&invalid, &only_reserved), "bad ref");
}

fn route_result() -> RouteResult {
    serde_json::from_value(json!({
        "choice_id": "codex/gpt-6.1-sol/high", "harness": "codex", "account": "codex-b",
        "model": "gpt-6.1-sol", "effort": "high", "source": "heuristic",
        "rationale": "small task; cheapest level with headroom",
        "alternatives": [
            {"choice_id": "claude/opus-5", "account": "claude-a"},
            {"choice_id": "codex/gpt-6.1-sol/low", "account": null},
        ],
        "ranked_accounts": ["codex-b", "codex-a"],
    }))
    .unwrap()
}

#[test]
fn acct_011_preview_shows_harness_account_model_rationale_and_alternatives() {
    let p = RoutePreview::from(route_result());
    assert_eq!(p.harness, Harness::Codex);
    assert_eq!(p.account, "codex-b");
    assert_eq!(p.model, "gpt-6.1-sol");
    assert_eq!(p.effort.as_deref(), Some("high"));
    assert_eq!(p.rationale, "small task; cheapest level with headroom");
    let alts: Vec<(&str, Option<&str>)> = p
        .alternatives
        .iter()
        .map(|a| (a.choice_id.as_str(), a.account.as_deref()))
        .collect();
    assert_eq!(
        alts,
        [
            ("claude/opus-5", Some("claude-a")),
            ("codex/gpt-6.1-sol/low", None)
        ]
    );
}

#[test]
fn acct_011_preview_without_alternatives_or_effort_is_still_complete() {
    let mut r = route_result();
    r.alternatives.clear();
    r.effort = None;
    let p = RoutePreview::from(r);
    assert!(p.alternatives.is_empty());
    assert_eq!(p.effort, None);
    assert_eq!(p.account, "codex-b");
}

#[test]
fn mesh_003_account_projects_current_holder() {
    let mut a = account("codex-a", Harness::Codex, 0, 1);
    a.holder = Some("builder".into());
    let view = build_accounts_view(&harnesses(vec![a]), now(), 20.0);
    assert_eq!(view.rows[0].holder.as_deref(), Some("builder"));
}
