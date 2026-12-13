//! Fixtures for the chat service tests: a real in-process SO supervisor (fake-harness
//! accounts) plus a `ChatService` over a temp SQLite store.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use so_core::RunState;
use so_core::proto::{GetRunParams, RunView};
use sorcar_agents::service::ChatService;
use sorcar_agents::spawn::ChatStartRequest;
use sorcar_agents::status::ChatStatus;
use sorcar_agents::store::ChatStore;
use sorcar_agents::view::{ChatViewModel, ItemView};
use sorcar_so::SoConnection;
use sorcar_so::testing::build::fake_harness;
use sorcar_so::testing::{
    PROMPT, SoTestEnv, WAIT_TIMEOUT, expect_stdin, finishing_script, first_turn, init_msg,
    result_msg, script, stdout_steps, write_executable,
};
use tokio::time::{Instant, timeout_at};

pub(crate) use sorcar_so::testing::idle_script;

// Leave time for nextest to report the failing phase before its 30 s CI timeout.
pub(crate) const LIVE_STEERING_TIMEOUT: Duration = Duration::from_secs(20);

/// A running supervisor, a service over it and the pieces tests poke at.
pub(crate) struct Fx {
    pub env: SoTestEnv,
    pub conn: SoConnection,
    pub svc: ChatService,
    pub db: tempfile::TempDir,
}

impl Fx {
    /// Accounts `(name, script)` of harness claude (cap 4), then the supervisor and a service.
    pub(crate) async fn new(accounts: &[(&str, String)]) -> Self {
        let env = SoTestEnv::new();
        for (name, s) in accounts {
            env.write_account(name, "claude", 4, s);
        }
        Self::with_env(env).await
    }

    /// A service over an environment whose accounts are already written.
    pub(crate) async fn with_env(env: SoTestEnv) -> Self {
        env.start_supervisor().await.unwrap();
        let conn = SoConnection::new(env.so_config_failing_spawn());
        let db = tempfile::tempdir().unwrap();
        let store = ChatStore::open(db.path().join("chats.db")).unwrap();
        let svc = ChatService::new(conn.clone(), store);
        Self { env, conn, svc, db }
    }

    /// Another service over the same store file and supervisor, as after an app restart.
    pub(crate) fn restarted(&self) -> (ChatService, SoConnection) {
        let conn = SoConnection::new(self.env.so_config_failing_spawn());
        let store = ChatStore::open(self.db.path().join("chats.db")).unwrap();
        (ChatService::new(conn.clone(), store), conn)
    }

    pub(crate) fn workspace(&self) -> String {
        self.env.repo().display().to_string()
    }

    /// A claude chat start request in the test repo.
    pub(crate) fn req(&self, prompt: &str) -> ChatStartRequest {
        ChatStartRequest {
            workspace_path: self.workspace(),
            harness: Some("claude".into()),
            prompt: prompt.into(),
            ..ChatStartRequest::default()
        }
    }

    pub(crate) async fn run_view(&self, chat: &str) -> RunView {
        let run = self.svc.run_id(chat).unwrap().expect("chat has a run");
        self.conn
            .get_run(GetRunParams {
                run,
                diff: false,
                diff_stat: false,
                verbose: false,
            })
            .await
            .unwrap()
    }

    /// Waits for a working chat whose harness is registered for live input in SO.
    pub(crate) async fn wait_running(&self, chat: &str, deadline: Instant) -> Result<(), String> {
        timeout_at(deadline, async {
            wait_status(&self.svc, chat, ChatStatus::Working).await;
            // Working includes Starting. SO registers the harness control before Running.
            eventually("SO run to reach Running", || async {
                let run = self.run_view(chat).await;
                assert!(
                    !run.state.is_terminal(),
                    "SO run finished before steering: {run:?}"
                );
                (run.state == RunState::Running).then_some(())
            })
            .await;
        })
        .await
        .map_err(|_| {
            format!(
                "timed out waiting for SO's live run for chat {chat}; last chat view: {:#?}",
                self.svc.view(chat)
            )
        })
    }

    /// Argv of every launch of the account's fake harness, oldest first.
    pub(crate) fn launches(&self, account: &str) -> Vec<Vec<String>> {
        log_records(&self.env, account)
            .iter()
            .filter_map(|v| {
                v["argv"].as_array().map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
            })
            .collect()
    }

    /// Every stdin line the account's fake harness read.
    pub(crate) fn stdin_lines(&self, account: &str) -> Vec<String> {
        log_records(&self.env, account)
            .iter()
            .filter_map(|v| v["stdin"].as_str().map(String::from))
            .collect()
    }
}

fn log_records(env: &SoTestEnv, account: &str) -> Vec<Value> {
    let text =
        std::fs::read_to_string(env.dir().join(format!("{account}.log"))).unwrap_or_default();
    let complete = text.rfind('\n').map_or("", |i| &text[..=i]);
    complete
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// An account whose first launch replays `first` and whose resumed launches replay `resume`.
pub(crate) fn write_resumable(env: &SoTestEnv, name: &str, first: &str, resume: &str) {
    let dir = env.dir();
    let first_p: PathBuf = dir.join(format!("{name}.first.jsonl"));
    let resume_p: PathBuf = dir.join(format!("{name}.resume.jsonl"));
    std::fs::write(&first_p, first).unwrap();
    std::fs::write(&resume_p, resume).unwrap();
    let wrapper = dir.join(format!("{name}.sh"));
    let body = format!(
        "#!/bin/sh\nexport FAKE_HARNESS_LOG={}\nS={}\ncase \" $* \" in\n  *\" --resume \"*) S={};;\nesac\nexport FAKE_HARNESS_SCRIPT=$S\nexec {} \"$@\"\n",
        dir.join(format!("{name}.log")).display(),
        first_p.display(),
        resume_p.display(),
        fake_harness().display()
    );
    write_executable(&wrapper, &body);
    env.write_account_binary(name, "claude", 4, &wrapper);
}

/// The claude turn fixture (a Bash tool call, its result, the reply "done") after the prompt.
pub(crate) fn turn() -> Vec<Value> {
    stdout_steps(&first_turn())
}

/// Reads one stdin line (whatever it is), then replays a full turn.
pub(crate) fn any_then_turn() -> String {
    let mut steps = vec![expect_stdin("")];
    steps.extend(turn());
    script(&steps)
}

/// Reads the prompt and ends on a claude usage limit.
pub(crate) fn quota_script() -> String {
    script(&[
        expect_stdin(PROMPT),
        json!({"stdout": init_msg()}),
        json!({"stdout": result_msg(json!({"is_error": true, "result": "Claude AI usage limit reached"}))}),
    ])
}

pub(crate) fn finishing() -> String {
    finishing_script()
}

/// Polls the chat view until `pred` holds; panics with the last view after the timeout.
pub(crate) async fn wait_view(
    svc: &ChatService,
    chat: &str,
    what: &str,
    pred: impl FnMut(&ChatViewModel) -> bool,
) -> ChatViewModel {
    wait_until_async(svc, chat, what, pred).await
}

pub(crate) async fn wait_until_async(
    svc: &ChatService,
    chat: &str,
    what: &str,
    mut pred: impl FnMut(&ChatViewModel) -> bool,
) -> ChatViewModel {
    let deadline = tokio::time::Instant::now() + WAIT_TIMEOUT;
    loop {
        let view = svc.view(chat).unwrap();
        if pred(&view) {
            return view;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub(crate) async fn wait_status(
    svc: &ChatService,
    chat: &str,
    status: ChatStatus,
) -> ChatViewModel {
    wait_view(svc, chat, &format!("status {status:?}"), |v| {
        v.status == status
    })
    .await
}

/// Polls an async condition (SO side effects) until it holds.
pub(crate) async fn eventually<T, F, Fut>(what: &str, mut cond: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Some(v) = cond().await {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub(crate) fn assistant_texts(v: &ChatViewModel) -> Vec<String> {
    v.items
        .iter()
        .filter_map(|i| match i {
            ItemView::Assistant { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

pub(crate) fn user_texts(v: &ChatViewModel) -> Vec<String> {
    v.items
        .iter()
        .filter_map(|i| match i {
            ItemView::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}
