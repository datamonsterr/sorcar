//! ACCT-003: manual and SO-run sign-in against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod acct_support;

use std::time::Duration;

use acct_support::{Fx, claude_without_credentials, claude_without_credentials_needs_sign_in};
use so_core::proto::{AccountLoginMode, AccountLoginState, SignInState};
use sorcar_agents::accounts::SignInOutcome;
use sorcar_so::testing::{SoTestEnv, WAIT_TIMEOUT, finishing_script, write_executable};

async fn within<T>(fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT_TIMEOUT, fut)
        .await
        .expect("timed out")
}

#[tokio::test]
async fn acct_003_manual_sign_in_polls_until_signed_in() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &finishing_script());
    let fx = Fx::over(env, &[]).await;
    let home = fx.env.home().join(".claude-a");

    let signin = fx.svc.sign_in("claude-a").await.unwrap();
    assert_eq!(signin.mode(), AccountLoginMode::Manual);
    let term = signin.terminal_request().expect("a terminal to open");
    assert_eq!(term.account, "claude-a");
    assert!(term.command.contains("claude-a"), "{term:?}");
    assert!(term.note.as_deref().unwrap_or_default().contains("/login"));

    let waiter = tokio::spawn({
        let signin = signin.clone();
        async move { signin.wait_until_signed_in(|_| {}).await }
    });
    // Still signed out while the user has not finished.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!waiter.is_finished());
    let p = signin.poll().await.unwrap();
    assert_eq!(p.state, AccountLoginState::Running);
    assert_eq!(p.signed_in, Some(claude_without_credentials()));
    assert_eq!(
        fx.svc.accounts().await.unwrap().rows[0].needs_sign_in,
        claude_without_credentials_needs_sign_in()
    );

    // The user signs in inside the terminal: the auth file appears.
    std::fs::write(home.join(".credentials.json"), "{}").unwrap();
    let outcome = within(waiter).await.unwrap().unwrap();
    assert_eq!(outcome, SignInOutcome::SignedIn);
    let row = fx.svc.accounts().await.unwrap().rows.remove(0);
    assert_eq!(row.signed_in, SignInState::SignedIn);
    assert!(!row.needs_sign_in);
    fx.stop().await;
}

#[tokio::test]
async fn acct_003_closing_the_terminal_cancels_the_sign_in() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &finishing_script());
    let fx = Fx::over(env, &[]).await;

    let signin = fx.svc.sign_in("claude-a").await.unwrap();
    let waiter = tokio::spawn({
        let signin = signin.clone();
        async move { signin.wait_until_signed_in(|_| {}).await }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    let last = signin.cancel().await.unwrap();
    assert_eq!(last.state, AccountLoginState::Cancelled);
    assert_eq!(
        within(waiter).await.unwrap().unwrap(),
        SignInOutcome::Cancelled
    );
    assert_eq!(
        fx.svc.accounts().await.unwrap().rows[0].needs_sign_in,
        claude_without_credentials_needs_sign_in()
    );
    // A new sign-in can start again.
    fx.svc
        .sign_in("claude-a")
        .await
        .unwrap()
        .cancel()
        .await
        .unwrap();
    fx.stop().await;
}

/// A codex account whose binary implements `login --device-auth`: it prints a device URL,
/// then (when `succeed`) writes the auth file and exits 0, else exits 1 without it.
fn codex_with_login(env: &SoTestEnv, succeed: bool) {
    let home = env.home().join(".codex-a");
    let auth = home.join("auth.json");
    let finish = if succeed {
        format!("echo '{{}}' > {}\n  exit 0", auth.display())
    } else {
        "echo login failed 1>&2\n  exit 1".to_string()
    };
    let bin = env.dir().join("codex-a-bin.sh");
    write_executable(
        &bin,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = login ] && [ \"$2\" = --device-auth ]; then\n  echo 'Open https://auth.example.com/device and enter code ABCD-1234'\n  /bin/sleep 1\n  {finish}\nfi\nexit 2\n"
        ),
    );
    env.write_account_binary("codex-a", "codex", 1, &bin);
}

#[tokio::test]
async fn acct_003_running_login_exit_zero_signs_in() {
    let env = SoTestEnv::new();
    codex_with_login(&env, true);
    let fx = Fx::over(env, &[]).await;
    assert!(fx.svc.accounts().await.unwrap().rows[0].needs_sign_in);

    let signin = fx.svc.sign_in("codex-a").await.unwrap();
    assert_eq!(signin.mode(), AccountLoginMode::Running);
    assert!(signin.terminal_request().is_none());
    assert_eq!(signin.url(), Some("https://auth.example.com/device"));

    let mut seen_running = false;
    let mut last = None;
    let outcome = within(signin.wait_until_signed_in(|p| {
        seen_running |= p.state == AccountLoginState::Running;
        last = Some(p.clone());
    }))
    .await
    .unwrap();
    assert_eq!(outcome, SignInOutcome::SignedIn);
    assert!(seen_running, "the login was observed while running");
    let last = last.unwrap();
    assert_eq!(last.state, AccountLoginState::Succeeded);
    assert_eq!(last.exit_code, Some(0));
    assert_eq!(last.url.as_deref(), Some("https://auth.example.com/device"));
    assert!(
        last.output_tail.contains("ABCD-1234"),
        "{}",
        last.output_tail
    );
    assert_eq!(
        fx.svc.accounts().await.unwrap().rows[0].signed_in,
        SignInState::SignedIn
    );
    fx.stop().await;
}

#[tokio::test]
async fn acct_003_running_login_failure_is_reported_with_output() {
    let env = SoTestEnv::new();
    codex_with_login(&env, false);
    let fx = Fx::over(env, &[]).await;
    let signin = fx.svc.sign_in("codex-a").await.unwrap();
    let outcome = within(signin.wait_until_signed_in(|_| {})).await.unwrap();
    match outcome {
        SignInOutcome::Failed {
            exit_code,
            output_tail,
        } => {
            assert_eq!(exit_code, Some(1));
            assert!(output_tail.contains("login failed"), "{output_tail}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    assert!(fx.svc.accounts().await.unwrap().rows[0].needs_sign_in);
    fx.stop().await;
}
