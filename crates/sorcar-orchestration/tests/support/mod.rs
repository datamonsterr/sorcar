#![cfg(unix)]
#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

//! Shared setup for `SupervisorBackend` end-to-end tests against an in-process SO supervisor.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Value, json};
use so_accounts::HostEnv;
use so_core::proto::{HelloParams, HelloResult, METHOD_HELLO};
use so_core::{Config, Platform};
use so_supervisor::transport::Endpoint;
use so_supervisor::{
    Supervisor, SupervisorClient, SupervisorHandle, SupervisorOptions, default_handlers,
};
pub(crate) use so_testkit::{
    TestEnv, WAIT_TIMEOUT, expect_stdin, first_turn, script, stdout_steps,
};
use sorcar_orchestration::backend::{
    SoError, SoEvent, SoEventKind, SoIsolation, SoRunInfo, SoRunState, SoSession, SpawnSpec,
};
use sorcar_orchestration::so_backend::{SupervisorBackend, SupervisorSession};
use tokio::sync::mpsc::UnboundedReceiver;

/// Default prompt used by fake-harness scripts in this suite.
pub(crate) const PROMPT: &str = "do the task";

/// Builds `fake-harness` from the `so-harness` manifest via `cargo metadata` into `<target>/so-fakes`.
pub(crate) fn fake_harness() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(build_fake_harness).clone()
}

fn build_fake_harness() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let meta_out = Command::new(&cargo)
        .args(["metadata", "--format-version", "1"])
        .stdin(Stdio::null())
        .output()
        .expect("run cargo metadata");
    assert!(
        meta_out.status.success(),
        "cargo metadata failed:\n{}",
        String::from_utf8_lossy(&meta_out.stderr)
    );
    let meta: Value = serde_json::from_slice(&meta_out.stdout).expect("parse cargo metadata");
    let target_dir = PathBuf::from(
        meta["target_directory"]
            .as_str()
            .expect("cargo metadata target_directory"),
    );
    let fakes_target = target_dir.join("so-fakes");
    let manifest_path = meta["packages"]
        .as_array()
        .expect("cargo metadata packages")
        .iter()
        .find(|p| p["name"].as_str() == Some("so-harness"))
        .and_then(|p| p["manifest_path"].as_str())
        .expect("so-harness manifest_path in cargo metadata");

    let build_out = Command::new(&cargo)
        .args([
            "build",
            "--manifest-path",
            manifest_path,
            "--features",
            "test-support",
            "--bin",
            "fake-harness",
            "--target-dir",
        ])
        .arg(&fakes_target)
        .arg("--message-format=json")
        .stdin(Stdio::null())
        .output()
        .expect("build fake-harness binary");
    assert!(
        build_out.status.success(),
        "cargo build fake-harness failed:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let stdout = String::from_utf8_lossy(&build_out.stdout);
    for line in stdout.lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if msg["reason"].as_str() != Some("compiler-artifact")
            || msg["target"]["name"].as_str() != Some("fake-harness")
        {
            continue;
        }
        if let Some(exe) = msg["executable"].as_str() {
            let path = PathBuf::from(exe);
            assert!(
                path.exists(),
                "cargo reported fake-harness at {} but it is missing",
                path.display()
            );
            return path;
        }
    }
    panic!("cargo build fake-harness reported no executable:\n{stdout}");
}

/// Runs `git` inside `dir`, asserting success and returning trimmed stdout.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let out = so_supervisor::runs::worktree::git_command(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A successful turn after `PROMPT` was read on stdin.
pub(crate) fn ok_script(extra_before: &[Value]) -> String {
    so_testkit::ok_script(PROMPT, extra_before)
}

/// A run that reads `PROMPT` and then waits to be cancelled or messaged.
pub(crate) fn idle_script() -> String {
    script(&[expect_stdin(PROMPT), json!({"stdout": first_turn()[0]})])
}

/// A fake-harness turn built from the recorded Claude transcript.
pub(crate) fn turn() -> Vec<Value> {
    stdout_steps(&first_turn())
}

/// Isolated temp environment with a git repository, fake accounts, and an in-process supervisor.
pub(crate) struct Env {
    pub inner: TestEnv,
    pub repo: PathBuf,
    pub config: Config,
}

impl Env {
    pub(crate) fn new() -> Self {
        let inner = TestEnv::new();
        let repo = inner.dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "t"]);
        std::fs::write(repo.join("a.txt"), "a").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);

        let mut config = Config::default();
        config.router.clef.key_file = inner
            .dir
            .path()
            .join("no-cloudflare.env")
            .to_string_lossy()
            .into_owned();
        config.accounts.pass_env = vec!["LLVM_PROFILE_FILE".into()];
        config.report.key_file = inner
            .dir
            .path()
            .join("no-cloudflare.env")
            .display()
            .to_string();
        config.notifications.desktop = false;

        Self {
            inner,
            repo,
            config,
        }
    }

    /// Writes a claude fake account replaying `script_text`.
    pub(crate) fn account(&self, name: &str, cap: u32, script_text: &str) {
        self.account_resumable(name, cap, script_text, None, None);
    }

    /// Writes a claude fake account with optional `--resume` and `--fork-session` scripts.
    pub(crate) fn account_resumable(
        &self,
        name: &str,
        cap: u32,
        first: &str,
        resume: Option<&str>,
        fork: Option<&str>,
    ) {
        let work_dir = self.inner.dir.path();
        let wrapper = work_dir.join(format!("{name}.sh"));
        let log = work_dir.join(format!("{name}.log"));
        let fake = fake_harness();
        let body = if resume.is_none() && fork.is_none() {
            let script_path = work_dir.join(format!("{name}.jsonl"));
            std::fs::write(&script_path, first).expect("write fake-harness script");
            format!(
                "#!/bin/sh\nexport FAKE_HARNESS_SCRIPT={}\nexport FAKE_HARNESS_LOG={}\nexec {} \"$@\"\n",
                script_path.display(),
                log.display(),
                fake.display()
            )
        } else {
            let write = |tag: &str, text: &str| {
                let p = work_dir.join(format!("{name}.{tag}.jsonl"));
                std::fs::write(&p, text).expect("write fake-harness script");
                p
            };
            let first_p = write("first", first);
            let resume_p = write("resume", resume.unwrap_or(first));
            let fork_p = write("fork", fork.unwrap_or(first));
            format!(
                "#!/bin/sh\nexport FAKE_HARNESS_LOG={}\nS={}\ncase \" $* \" in\n  *\" --fork-session \"*) S={};;\n  *\" --resume \"*) S={};;\nesac\nexport FAKE_HARNESS_SCRIPT=$S\nexec {} \"$@\"\n",
                log.display(),
                first_p.display(),
                fork_p.display(),
                resume_p.display(),
                fake.display()
            )
        };
        so_testkit::write_executable(&wrapper, &body);
        self.inner
            .write_account_toml(name, "claude", &wrapper, Some(cap));
    }

    /// Starts an in-process supervisor against this environment.
    pub(crate) async fn start(&self) -> SupervisorHandle {
        let host = HostEnv {
            home: self.inner.home.clone(),
            path_var: Some("/usr/bin:/bin".into()),
            platform: Platform::current(),
        };
        let opts = SupervisorOptions::new(
            self.inner.paths.clone(),
            self.config.clone(),
            self.inner.sock.clone(),
        )
        .with_idle_exit(Duration::from_secs(600))
        .with_reap_interval(Duration::from_secs(30))
        .with_lock_wait(Duration::ZERO)
        .with_host(host)
        .with_setup(default_handlers);
        Supervisor::start(opts).await.unwrap()
    }

    /// Creates a `SupervisorBackend` pointed at the running supervisor.
    pub(crate) fn backend(&self, h: &SupervisorHandle) -> SupervisorBackend {
        SupervisorBackend::new(Endpoint::new(h.socket_path()), self.inner.paths.clone())
    }

    /// Default `SpawnSpec` targeting `account` in `self.repo`.
    pub(crate) fn spawn_spec(&self, account: &str, isolation: SoIsolation) -> SpawnSpec {
        SpawnSpec {
            prompt: PROMPT.into(),
            harness: Some("claude".into()),
            account: Some(account.into()),
            model: None,
            effort: None,
            cwd: Some(self.repo.clone()),
            isolation,
            review: false,
            checks: Vec::new(),
            check_attempts: None,
            name: None,
        }
    }

    /// Reads the live RPC token for `run_id` from `<paths.run_dir(run_id)>/rpc-token`.
    pub(crate) fn run_token(&self, run_id: &str) -> String {
        std::fs::read_to_string(self.inner.paths.run_dir(run_id).join("rpc-token")).unwrap()
    }

    /// Opens a raw `SupervisorClient` authenticated as `run_id` via its `rpc-token`.
    pub(crate) async fn as_run_client(
        &self,
        h: &SupervisorHandle,
        run_id: &str,
    ) -> SupervisorClient {
        let token = self.run_token(run_id);
        let client = SupervisorClient::connect(h.socket_path()).await.unwrap();
        let _: HelloResult = client
            .call(
                METHOD_HELLO,
                HelloParams {
                    client: "subagent-test".into(),
                    cwd: self.repo.to_string_lossy().into_owned(),
                    run_id: Some(run_id.to_string()),
                    run_token: Some(token),
                    operator_token: None,
                    pid: None,
                    inspect: false,
                },
            )
            .await
            .unwrap();
        client
    }
}

/// Waits on `events` until `pred` matches an event, failing on timeout or channel close.
pub(crate) async fn wait_event<F>(
    events: &mut UnboundedReceiver<SoEvent>,
    desc: &str,
    mut pred: F,
) -> SoEvent
where
    F: FnMut(&SoEvent) -> bool,
{
    tokio::time::timeout(WAIT_TIMEOUT, async {
        while let Some(ev) = events.recv().await {
            if pred(&ev) {
                return ev;
            }
        }
        panic!("event stream closed before observing: {desc}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out after {WAIT_TIMEOUT:?} waiting for event: {desc}"))
}

/// Waits for a `StateChanged` event putting `run_id` into `state`.
pub(crate) async fn wait_state_event(
    events: &mut UnboundedReceiver<SoEvent>,
    run_id: &str,
    state: SoRunState,
) -> SoEvent {
    let want = state.as_str();
    wait_event(events, &format!("run {run_id} -> {want}"), |ev| {
        ev.run_id.as_deref() == Some(run_id)
            && ev.kind == SoEventKind::StateChanged
            && ev.data["to"].as_str() == Some(want)
    })
    .await
}

/// Polls `session.get_run(run_id, false)` until `pred` returns `true`.
pub(crate) async fn wait_run_info<F>(
    session: &SupervisorSession,
    run_id: &str,
    desc: &str,
    mut pred: F,
) -> SoRunInfo
where
    F: FnMut(&SoRunInfo) -> bool,
{
    let deadline = tokio::time::Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Ok(info) = session.get_run(run_id, false).await
            && pred(&info)
        {
            return info;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run {run_id} never satisfied `{desc}` within {WAIT_TIMEOUT:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Asserts that `res` is a `SoError` with JSON-RPC error code `code`.
pub(crate) fn assert_rpc_code<T: std::fmt::Debug>(res: Result<T, SoError>, code: i64) {
    let err = res.expect_err("expected SoError");
    assert_eq!(err.code, Some(code), "unexpected error: {err:?}");
}
