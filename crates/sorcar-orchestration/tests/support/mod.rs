#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

//! Shared setup for `SupervisorBackend` end-to-end tests against an in-process SO supervisor.

use std::time::Duration;

use serde_json::Value;
use so_core::proto::{HelloParams, HelloResult, METHOD_HELLO};
use sorcar_orchestration::backend::{
    SoError, SoEvent, SoEventKind, SoIsolation, SoRunInfo, SoRunState, SpawnSpec,
};
use sorcar_orchestration::so_backend::{SupervisorBackend, SupervisorSession};
use sorcar_so::SupervisorClient;
pub(crate) use sorcar_so::testing::{PROMPT, WAIT_TIMEOUT, idle_script};
use sorcar_so::testing::{SoTestEnv, build::fake_harness, write_executable};
use tokio::sync::mpsc::UnboundedReceiver;

/// A successful turn after `PROMPT` was read on stdin.
pub(crate) fn ok_script(extra_before: &[Value]) -> String {
    sorcar_so::testing::ok_script(PROMPT, extra_before)
}

/// A fake-harness turn built from the recorded Claude transcript.
pub(crate) fn turn() -> Vec<Value> {
    sorcar_so::testing::stdout_steps(&sorcar_so::testing::first_turn())
}

/// Orchestration's fake account scripts and sessions over the shared SO fixture.
pub(crate) struct Env {
    pub(crate) inner: SoTestEnv,
}

impl Env {
    pub(crate) fn new() -> Self {
        Self {
            inner: SoTestEnv::new(),
        }
    }

    /// Writes a claude fake account replaying `script_text`.
    pub(crate) fn account(&self, name: &str, cap: u32, script_text: &str) {
        self.inner.write_account(name, "claude", cap, script_text);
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
        let work_dir = self.inner.dir();
        let wrapper = work_dir.join(format!("{name}.sh"));
        let log = work_dir.join(format!("{name}.log"));
        let fake = fake_harness();
        let write = |tag: &str, text: &str| {
            let p = work_dir.join(format!("{name}.{tag}.jsonl"));
            std::fs::write(&p, text).expect("write fake-harness script");
            p
        };
        let first_p = write("first", first);
        let resume_p = write("resume", resume.unwrap_or(first));
        let fork_p = write("fork", fork.unwrap_or(first));
        let body = format!(
            "#!/bin/sh\nexport FAKE_HARNESS_LOG={}\nS={}\ncase \" $* \" in\n  *\" --fork-session \"*) S={};;\n  *\" --resume \"*) S={};;\nesac\nexport FAKE_HARNESS_SCRIPT=$S\nexec {} \"$@\"\n",
            log.display(),
            first_p.display(),
            fork_p.display(),
            resume_p.display(),
            fake.display()
        );
        write_executable(&wrapper, &body);
        self.inner
            .write_account_binary(name, "claude", cap, &wrapper);
    }

    /// Starts the in-process test supervisor.
    pub(crate) async fn start(&self) {
        self.inner.start_supervisor().await.unwrap();
    }

    /// Stops the in-process test supervisor.
    pub(crate) async fn stop(&self) {
        self.inner.stop_supervisor().await;
    }

    /// Creates a `SupervisorBackend` pointed at the test supervisor.
    pub(crate) fn backend(&self) -> SupervisorBackend {
        SupervisorBackend::from_config(&self.inner.so_config_failing_spawn())
    }

    /// Default `SpawnSpec` targeting `account` in the test repository.
    pub(crate) fn spawn_spec(&self, account: &str, isolation: SoIsolation) -> SpawnSpec {
        SpawnSpec {
            machine: None,
            prompt: PROMPT.into(),
            harness: Some("claude".into()),
            account: Some(account.into()),
            model: None,
            effort: None,
            cwd: Some(self.inner.repo().to_path_buf()),
            isolation,
            review: false,
            checks: Vec::new(),
            check_attempts: None,
            name: None,
        }
    }

    /// Reads the live RPC token for `run_id` from `<paths.run_dir(run_id)>/rpc-token`.
    pub(crate) fn run_token(&self, run_id: &str) -> String {
        std::fs::read_to_string(self.inner.paths().run_dir(run_id).join("rpc-token")).unwrap()
    }

    /// Opens a raw `SupervisorClient` authenticated as `run_id` via its `rpc-token`.
    pub(crate) async fn as_run_client(&self, run_id: &str) -> SupervisorClient {
        let token = self.run_token(run_id);
        let client = SupervisorClient::connect(self.inner.socket())
            .await
            .unwrap();
        let _: HelloResult = client
            .call(
                METHOD_HELLO,
                HelloParams {
                    client: "subagent-test".into(),
                    cwd: self.inner.repo().to_string_lossy().into_owned(),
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
    assert_eq!(err.rpc_code(), Some(code), "unexpected error: {err:?}");
}
