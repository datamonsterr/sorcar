//! Fixtures: a real in-process SO supervisor (fake-harness accounts) plus a sorcar runtime
//! serving the agents module over a temp profile.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::sync::Arc;

use serde_json::{Value, json};
use sorcar_agents_rpc::AgentsModule;
use sorcar_rpc::client::{CallOptions, Client};
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::RpcError;
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
use sorcar_so::SoConnection;
use sorcar_so::testing::build::fake_harness;
use sorcar_so::testing::{
    PROMPT, SoTestEnv, expect_stdin, first_turn, script, stdout_steps, write_executable,
};

/// SO supervisor + runtime with the agents module.
pub(crate) struct Fx {
    pub env: SoTestEnv,
    pub rt: RuntimeHandle,
    pub dir: tempfile::TempDir,
}

impl Fx {
    /// Claude accounts `(name, script)` (cap 4), the supervisor and the runtime.
    pub(crate) async fn new(accounts: &[(&str, String)]) -> Self {
        let env = SoTestEnv::new();
        for (name, s) in accounts {
            env.write_account(name, "claude", 4, s);
        }
        Self::with_env(env).await
    }

    /// A runtime over an environment whose accounts are already written.
    pub(crate) async fn with_env(env: SoTestEnv) -> Self {
        env.start_supervisor().await.unwrap();
        Self::over(env).await
    }

    /// A runtime over `env` without starting its supervisor.
    pub(crate) async fn over(env: SoTestEnv) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = SoConnection::new(env.so_config_failing_spawn());
        let module = AgentsModule::new(conn, dir.path().join("chats.db"));
        let rt = RuntimeBuilder::new(Profile::at(dir.path()))
            .module(Arc::new(module))
            .start()
            .await
            .unwrap();
        Self { env, rt, dir }
    }

    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.rt.call_local(method, params).await
    }

    /// The same call over the real IPC client.
    pub(crate) async fn call_ipc(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let client = Client::connect(self.rt.info()).await?;
        client.call(method, params, CallOptions::default()).await
    }

    pub(crate) fn workspace(&self) -> String {
        self.env.repo().display().to_string()
    }

    /// `chat.start` params for a claude chat in the test repo.
    pub(crate) fn start_params(&self, prompt: &str) -> Value {
        json!({ "workspace": self.workspace(), "harness": "claude", "prompt": prompt })
    }

    /// Starts a chat and returns its id.
    pub(crate) async fn start(&self, prompt: &str) -> String {
        let r = self
            .call("chat.start", self.start_params(prompt))
            .await
            .unwrap();
        r["chatId"].as_str().unwrap().to_string()
    }

    /// `chat.wait`s (as the CLI sends it: timeout as a string) until the turn ended.
    pub(crate) async fn wait_done(&self, chat: &str) -> Value {
        let r = self
            .call("chat.wait", json!({ "chat": chat, "timeout-ms": "60000" }))
            .await
            .unwrap();
        assert_eq!(r["timedOut"], json!(false), "{r:#}");
        r
    }
}

/// The texts of the assistant rows of a serialized chat view.
pub(crate) fn assistant_texts(view: &Value) -> Vec<String> {
    view["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["Assistant"]["text"].as_str().map(String::from))
        .collect()
}

/// An account whose first launch replays `first` and whose resumed launches replay `resume`.
pub(crate) fn write_resumable(env: &SoTestEnv, name: &str, first: &str, resume: &str) {
    let dir = env.dir();
    let first_p = dir.join(format!("{name}.first.jsonl"));
    let resume_p = dir.join(format!("{name}.resume.jsonl"));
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

/// A script that reads `expected` on stdin, then replays a full turn (tool call, reply "done").
pub(crate) fn script_resume(expected: &str) -> String {
    let mut steps = vec![expect_stdin(expected)];
    steps.extend(stdout_steps(&first_turn()));
    script(&steps)
}

/// The prompt the fake accounts expect.
pub(crate) const FIRST_PROMPT: &str = PROMPT;
