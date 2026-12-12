//! ACCT-004: no credential file content or token ever leaves the account service.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod acct_support;

use std::time::Duration;

use acct_support::{Fx, tree_contains};
use so_core::Harness;
use sorcar_so::testing::{SoTestEnv, finishing_script};

const CANARY: &str = "sk-canary-7f3a9c1e5b2d4a60";

fn plant(path: &std::path::Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

#[tokio::test]
async fn acct_004_canary_token_never_leaks() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    env.write_account("codex-a", "codex", 2, &finishing_script());
    let home = env.home().to_path_buf();
    let planted = [
        home.join(".claude-a/.credentials.json"),
        home.join(".claude-a/.claude.json"),
        home.join(".codex-a/auth.json"),
        home.join(".codex/auth.json"),
        home.join(".claude/.credentials.json"),
    ];
    for p in &planted {
        plant(
            p,
            &format!(r#"{{"access_token":"{CANARY}","tokens":{{"id_token":"{CANARY}"}}}}"#),
        );
    }
    let fx = Fx::over(env, &["codex-a"]).await;

    // Everything the service returns, serialized (and the errors, debug-printed).
    let mut seen: Vec<String> = Vec::new();
    keep(&mut seen, &fx.svc.accounts().await.unwrap());
    keep(&mut seen, &fx.svc.status_bar().await);
    keep(
        &mut seen,
        &fx.svc.add(Harness::Claude, None, None).await.unwrap(),
    );
    keep(&mut seen, &fx.svc.flag("claude-a", 2).await.unwrap());
    keep(&mut seen, &fx.svc.clear_flag("claude-a").await.unwrap());
    keep(&mut seen, &fx.svc.disable("claude-a").await.unwrap());
    keep(&mut seen, &fx.svc.enable("claude-a").await.unwrap());
    keep(
        &mut seen,
        &fx.svc.route_preview("do the task").await.unwrap(),
    );
    let scan = fx.svc.import_scan(&home).await.unwrap();
    assert!(!scan.logins.is_empty(), "the scan found the planted homes");
    keep(&mut seen, &scan);
    let signin = fx.svc.sign_in("claude-a").await.unwrap();
    keep(&mut seen, &signin.terminal_request());
    seen.push(format!("{signin:?} {:?}", signin.url()));
    keep(&mut seen, &signin.poll().await.unwrap());
    keep(&mut seen, &signin.cancel().await.unwrap());
    let err = fx.svc.sign_in("nope").await.unwrap_err();
    seen.push(format!("{err:?} {err}"));
    assert!(fx.svc.remove("claude-1", "claude-1", false).await.unwrap());
    keep(&mut seen, &fx.svc.accounts().await.unwrap());
    tokio::time::sleep(Duration::from_millis(100)).await;

    for s in &seen {
        assert!(!s.contains(CANARY), "returned value leaks the canary: {s}");
    }
    // Nothing the service or SO wrote (config dir, state db, logs, wrappers) has it: only the
    // planted credential files do.
    let skip: Vec<&std::path::Path> = planted.iter().map(std::path::PathBuf::as_path).collect();
    assert_eq!(tree_contains(fx.env.dir(), CANARY, &skip), None);
    // And the credential files were left alone.
    for p in &planted {
        assert!(std::fs::read_to_string(p).unwrap().contains(CANARY));
    }
    fx.stop().await;
}

/// Records the JSON of a returned value.
fn keep<T: serde::Serialize>(seen: &mut Vec<String>, v: &T) {
    seen.push(serde_json::to_string(v).unwrap());
}
