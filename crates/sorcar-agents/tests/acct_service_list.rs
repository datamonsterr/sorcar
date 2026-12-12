//! ACCT-001, ACCT-002, ACCT-014 against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod acct_support;

use acct_support::{
    Fx, claude_without_credentials, claude_without_credentials_needs_sign_in, fast_options, names,
    pinned, wait_accounts,
};
use so_core::Harness;
use so_core::proto::SignInState;
use sorcar_agents::accounts::{AccountError, AccountService, NAME_RULE};
use sorcar_so::SoConnection;
use sorcar_so::testing::{SoTestEnv, finishing_script, idle_script};

#[tokio::test]
async fn acct_001_lists_real_accounts_with_load_reserved_disabled() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &idle_script());
    env.write_account("claude-res", "claude", 2, &finishing_script());
    env.write_account("claude-off", "claude", 2, &finishing_script());
    let fx = Fx::over(env, &["claude-res"]).await;
    fx.svc.disable("claude-off").await.unwrap();
    let run = fx
        .conn
        .spawn(pinned(&fx.env, "claude-a"))
        .await
        .unwrap()
        .run_id;

    let v = wait_accounts(&fx.svc, |v| {
        v.rows
            .iter()
            .any(|r| r.name == "claude-a" && r.load == "1/1")
    })
    .await;
    assert_eq!(names(&v), ["claude-a", "claude-off", "claude-res"]);
    let row = |n: &str| v.rows.iter().find(|r| r.name == n).unwrap();
    assert_eq!(row("claude-a").load, "1/1");
    assert!(!row("claude-a").reserved && !row("claude-a").disabled);
    assert!(row("claude-res").reserved);
    assert_eq!(row("claude-res").load, "0/2");
    assert!(row("claude-off").disabled);
    assert_eq!(row("claude-a").signed_in, claude_without_credentials());
    assert_eq!(
        row("claude-a").needs_sign_in,
        claude_without_credentials_needs_sign_in()
    );

    fx.conn.cancel(&run).await.unwrap();
    fx.stop().await;
}

#[tokio::test]
async fn acct_002_add_generates_lowest_free_name() {
    let env = SoTestEnv::new();
    env.write_account("claude-1", "claude", 1, &finishing_script());
    env.write_account("claude-3", "claude", 1, &finishing_script());
    let fx = Fx::over(env, &[]).await;

    let row = fx.svc.add(Harness::Claude, None, None).await.unwrap();
    assert_eq!(row.name, "claude-2");
    assert_eq!(row.harness, Harness::Claude);
    let row = fx.svc.add(Harness::Claude, None, None).await.unwrap();
    assert_eq!(row.name, "claude-4");
    // Another harness numbers on its own.
    let row = fx.svc.add(Harness::Codex, None, None).await.unwrap();
    assert_eq!(row.name, "codex-1");

    let v = fx.svc.accounts().await.unwrap();
    assert_eq!(
        names(&v),
        ["claude-1", "claude-2", "claude-3", "claude-4", "codex-1"]
    );
    fx.stop().await;
}

#[tokio::test]
async fn acct_002_invalid_name_refused_nothing_created() {
    let fx = Fx::new(&[]).await;
    let err = fx
        .svc
        .add(Harness::Codex, Some("Codex_1".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AccountError::InvalidName(_)), "{err:?}");
    assert!(err.to_string().contains(NAME_RULE), "{err}");

    assert!(fx.svc.accounts().await.unwrap().rows.is_empty());
    assert_eq!(
        std::fs::read_dir(fx.env.paths().accounts_dir()).map_or(0, Iterator::count),
        0
    );
    assert!(!fx.env.home().join(".Codex_1").exists());
    fx.stop().await;
}

#[tokio::test]
async fn acct_002_shadowing_name_refused() {
    let fx = Fx::new(&[]).await;
    // `claude` is a reserved binary name.
    let err = fx
        .svc
        .add(Harness::Claude, Some("claude".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AccountError::InvalidName(_)), "{err:?}");
    // `ls` is a valid name that would shadow /bin/ls: refused before SO is called.
    let err = fx
        .svc
        .add(Harness::Claude, Some("ls".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AccountError::ShadowsCommand(_)), "{err:?}");

    // Without the pre-check SO refuses it, and its own message reaches the caller.
    let mut options = fast_options();
    options.path_var = None;
    let no_precheck =
        AccountService::with_options(SoConnection::new(fx.env.so_config_failing_spawn()), options);
    let err = no_precheck
        .add(Harness::Claude, Some("ls".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AccountError::So(_)), "{err:?}");
    let msg = err.user_message();
    assert!(msg.contains("ls"), "{msg}");
    assert!(!msg.contains("SO error"), "{msg}");

    assert!(fx.svc.accounts().await.unwrap().rows.is_empty());
    assert!(!fx.env.home().join(".ls").exists());
    fx.stop().await;
}

#[tokio::test]
async fn acct_014_import_scan_offers_existing_homes_and_links_them() {
    let fx = Fx::new(&[]).await;
    let home = fx.env.home().to_path_buf();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(home.join(".codex/auth.json"), "{}").unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();

    let scan = fx.svc.import_scan(&home).await.unwrap();
    assert_eq!(scan.logins.len(), 2, "{scan:?}");
    let codex = scan
        .logins
        .iter()
        .find(|l| l.harness == Harness::Codex)
        .unwrap();
    let claude = scan
        .logins
        .iter()
        .find(|l| l.harness == Harness::Claude)
        .unwrap();
    assert_eq!(codex.home, home.join(".codex"));
    assert_eq!(claude.home, home.join(".claude"));

    for login in &scan.logins {
        let row = fx.svc.import(login).await.unwrap();
        assert_eq!(row.name, login.name);
        // Linked to the existing home: SO's account file points at it.
        let file = std::fs::read_to_string(fx.env.paths().account_file(&login.name)).unwrap();
        assert!(file.contains(&*login.home.to_string_lossy()), "{file}");
        assert_eq!(row.signed_in, SignInState::SignedIn);
    }
    assert_eq!(fx.svc.accounts().await.unwrap().rows.len(), 2);
    // Nothing was copied into, or added to, the credential homes.
    assert_eq!(std::fs::read_dir(home.join(".codex")).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(home.join(".claude")).unwrap().count(), 1);
    // They are linked now: the next scan offers nothing.
    assert!(fx.svc.import_scan(&home).await.unwrap().logins.is_empty());
    fx.stop().await;
}
