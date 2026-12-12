//! Shared fixtures for the `acct_*` integration tests: a real in-process SO supervisor over a
//! temp config dir (Unix only) whose config can reserve accounts, plus an `AccountService`.
#![cfg(unix)]
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::Path;
use std::time::Duration;

use so_accounts::HostEnv;
use so_core::proto::{SignInState, SpawnParams};
use so_core::{Config, Isolation, Platform};
use so_supervisor::{Supervisor, SupervisorHandle, SupervisorOptions, default_handlers};
use sorcar_agents::accounts::{AccountService, AccountServiceOptions, AccountsView};
use sorcar_so::SoConnection;
use sorcar_so::testing::{PROMPT, SoTestEnv, WAIT_TIMEOUT};

/// A supervisor with its own config (`reserved` accounts) over a [`SoTestEnv`] directory.
pub(crate) struct Fx {
    pub env: SoTestEnv,
    pub conn: SoConnection,
    pub svc: AccountService,
    handle: Option<SupervisorHandle>,
}

/// What SO reports for a Claude account without `.credentials.json`. On macOS Claude may keep
/// its credentials in the Keychain, so SO cannot tell and reports `Unknown` there.
pub(crate) fn claude_without_credentials() -> SignInState {
    if Platform::current() == Platform::MacOs {
        SignInState::Unknown
    } else {
        SignInState::SignedOut
    }
}

/// Whether a Claude account without `.credentials.json` is flagged as needing sign-in
/// (only a definite `SignedOut` is).
pub(crate) fn claude_without_credentials_needs_sign_in() -> bool {
    claude_without_credentials() == SignInState::SignedOut
}

pub(crate) fn fast_options() -> AccountServiceOptions {
    AccountServiceOptions {
        poll_interval: Duration::from_millis(100),
        status_timeout: Duration::from_secs(5),
        // The supervisor's host PATH, so name shadowing is checked against the same dirs.
        path_var: Some("/usr/bin:/bin".into()),
        ..AccountServiceOptions::default()
    }
}

impl Fx {
    /// Writes no accounts; add them with `env.write_account` before or after.
    pub(crate) async fn new(reserved: &[&str]) -> Self {
        let env = SoTestEnv::new();
        Self::over(env, reserved).await
    }

    /// Starts the supervisor over `env` (call after writing accounts, or before: SO reads the
    /// account files on every call).
    pub(crate) async fn over(env: SoTestEnv, reserved: &[&str]) -> Self {
        let handle = start_supervisor(&env, reserved).await;
        let conn = SoConnection::new(env.so_config_failing_spawn());
        let mut options = fast_options();
        options.home = Some(env.home().to_path_buf());
        let svc = AccountService::with_options(conn.clone(), options);
        Self {
            env,
            conn,
            svc,
            handle: Some(handle),
        }
    }

    pub(crate) async fn stop(mut self) {
        if let Some(h) = self.handle.take() {
            drop(self.svc);
            drop(self.conn);
            h.shutdown().await;
        }
    }
}

async fn start_supervisor(env: &SoTestEnv, reserved: &[&str]) -> SupervisorHandle {
    let no_key = env.dir().join("no-cloudflare.env");
    let mut config = Config::default();
    config.router.clef.key_file = no_key.to_string_lossy().into_owned();
    config.report.key_file = no_key.to_string_lossy().into_owned();
    config.accounts.pass_env = vec!["LLVM_PROFILE_FILE".into()];
    // Auto routing: one claude choice for every complexity, and no decider key.
    config.router.levels = so_testkit::levels(&["claude/claude-sonnet-5-5/medium"]);
    config.router.jev.key_env = "SORCAR_ACCT_TEST_NO_SUCH_KEY".into();
    config.orchestrator.reserved_accounts = reserved.iter().map(|s| (*s).to_string()).collect();
    let host = HostEnv {
        home: env.home().to_path_buf(),
        path_var: Some("/usr/bin:/bin".into()),
        platform: Platform::current(),
    };
    let opts = SupervisorOptions::new(env.paths().clone(), config, env.socket().to_path_buf())
        .with_idle_exit(Duration::from_secs(600))
        .with_lock_wait(Duration::ZERO)
        .with_host(host)
        .with_setup(default_handlers);
    Supervisor::start(opts).await.expect("start supervisor")
}

/// Spawn parameters that pin `account` (harness `claude`) in the test repo.
pub(crate) fn pinned(env: &SoTestEnv, account: &str) -> SpawnParams {
    SpawnParams {
        prompt: Some(PROMPT.into()),
        harness: Some("claude".into()),
        account: Some(account.into()),
        cwd: Some(env.repo().display().to_string()),
        isolation: Some(Isolation::None),
        prose_result: true,
        ..SpawnParams::default()
    }
}

/// Auto-routed spawn parameters (no harness, no account).
pub(crate) fn auto(env: &SoTestEnv) -> SpawnParams {
    SpawnParams {
        prompt: Some(PROMPT.into()),
        cwd: Some(env.repo().display().to_string()),
        isolation: Some(Isolation::None),
        prose_result: true,
        ..SpawnParams::default()
    }
}

/// The account a run was started on.
pub(crate) async fn run_account(conn: &SoConnection, run: &str) -> Option<String> {
    let params = so_core::proto::GetRunParams {
        run: run.into(),
        diff: false,
        diff_stat: false,
        verbose: false,
    };
    conn.get_run(params).await.unwrap().account
}

/// Polls the accounts view until `done` holds; panics after `WAIT_TIMEOUT`.
pub(crate) async fn wait_accounts(
    svc: &AccountService,
    done: impl FnMut(&AccountsView) -> bool,
) -> AccountsView {
    wait_until_async(svc, WAIT_TIMEOUT, done).await
}

pub(crate) async fn wait_until_async(
    svc: &AccountService,
    timeout: Duration,
    mut done: impl FnMut(&AccountsView) -> bool,
) -> AccountsView {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let v = svc.accounts().await.unwrap();
        if done(&v) {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for accounts: {v:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The names of all rows, sorted.
pub(crate) fn names(v: &AccountsView) -> Vec<String> {
    let mut n: Vec<String> = v.rows.iter().map(|r| r.name.clone()).collect();
    n.sort();
    n
}

/// Whether `dir` (recursively) holds a file whose bytes contain `needle`, ignoring `skip`.
pub(crate) fn tree_contains(
    dir: &Path,
    needle: &str,
    skip: &[&Path],
) -> Option<std::path::PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if skip.contains(&p.as_path()) {
            continue;
        }
        if p.is_dir() {
            if let Some(hit) = tree_contains(&p, needle, skip) {
                return Some(hit);
            }
        } else if let Ok(bytes) = std::fs::read(&p)
            && bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
        {
            return Some(p);
        }
    }
    None
}
