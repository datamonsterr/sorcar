//! Isolated runtime + fake-SO fixture for desktop chat golden journeys.
#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sorcar_agents_rpc::AgentsModule;
use sorcar_rpc::profile::Profile;
use sorcar_runtime::{LocalClient, RuntimeBuilder, RuntimeHandle};
use sorcar_so::SoConnection;
use sorcar_so::testing::SoTestEnv;
use tokio::runtime::{Handle, Runtime};

use crate::model::bridge::{BridgeCall, BridgeError, RuntimeBridge, SharedBridge};

struct ChatTestBridge {
    tokio: Handle,
    client: LocalClient,
}

impl RuntimeBridge for ChatTestBridge {
    fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        self.tokio.block_on(self.call_async(method, params))
    }

    fn call_async<'a>(&'a self, method: &'a str, params: Value) -> BridgeCall<'a> {
        Box::pin(async move {
            self.client
                .call(method, params)
                .await
                .map_err(|error| BridgeError::new(error.code, error.message))
        })
    }

    fn subscribe(&self, topic: &str) -> Receiver<Value> {
        let (tx, rx) = channel();
        let Ok((_sub_id, mut bus_rx)) = self.client.events().subscribe_local(topic, None) else {
            return rx;
        };
        self.tokio.spawn(async move {
            while let Some(notif) = bus_rx.recv().await {
                if let Some(data) = notif.params.get("data").cloned()
                    && tx.send(data).is_err()
                {
                    break;
                }
            }
        });
        rx
    }
}

/// Isolated test runtime connected to an in-process fake SO supervisor.
pub(crate) struct ChatTestRuntime {
    pub(crate) tokio: Runtime,
    pub(crate) bridge: SharedBridge,
    pub(crate) env: Option<SoTestEnv>,
    pub(crate) conn: SoConnection,
    profile_dir: PathBuf,
    runtime: Option<RuntimeHandle>,
}

impl ChatTestRuntime {
    /// Starts (or restarts) a sorcar runtime at `profile_dir` over an existing [`SoTestEnv`].
    pub(crate) fn start_with_env(profile_dir: &Path, env: SoTestEnv) -> Self {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .expect("chat test executor");
        let (conn, runtime) = tokio
            .block_on(async {
                env.start_supervisor()
                    .await
                    .expect("fake SO supervisor start");
                let conn = SoConnection::new(env.so_config_failing_spawn());
                let chat_db = profile_dir.join("chats.db");
                let agents = AgentsModule::new(conn.clone(), chat_db);
                let backend = sorcar_so::session::SupervisorBackend::from_config(
                    &env.so_config_failing_spawn(),
                );
                let store =
                    sorcar_core::store::Store::open(sorcar_core::paths::db_path(profile_dir))
                        .expect("board store");
                let engine = sorcar_orchestration::engine::Orchestrator::new(backend, store);
                let board = sorcar_orchestration_rpc::OrchestrationModule::with_engine(engine);
                let runtime = RuntimeBuilder::new(Profile::at(profile_dir))
                    .with_workspaces()?
                    .with_terminals()?
                    .module(Arc::new(agents))
                    .with_orchestration(board)
                    .start()
                    .await?;
                Ok::<_, sorcar_rpc::proto::RpcError>((conn, runtime))
            })
            .expect("chat test runtime");
        let bridge: SharedBridge = Arc::new(ChatTestBridge {
            tokio: tokio.handle().clone(),
            client: runtime.local_client(),
        });
        Self {
            tokio,
            bridge,
            env: Some(env),
            conn,
            profile_dir: profile_dir.to_path_buf(),
            runtime: Some(runtime),
        }
    }

    /// Shuts down the runtime and supervisor (preserving `profile_dir` and `env`) and starts
    /// a fresh one to simulate an app restart.
    pub(crate) fn restart(mut self) -> Self {
        if let Some(runtime) = self.runtime.take() {
            self.tokio
                .block_on(runtime.shutdown())
                .expect("runtime shutdown");
        }
        let env = self.env.take().expect("SoTestEnv");
        self.tokio.block_on(env.stop_supervisor());
        let profile_dir = self.profile_dir.clone();
        drop(self);
        Self::start_with_env(&profile_dir, env)
    }
}

impl Drop for ChatTestRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            self.tokio
                .block_on(runtime.shutdown())
                .expect("runtime shutdown");
        }
    }
}

/// Waits for a causal event on `rx` matching `pred` while pumping GPUI's test loop, returning the matching event payload.
pub(crate) fn await_causal_event(
    rx: &Receiver<Value>,
    visual: &mut gpui::VisualTestContext,
    what: &str,
    timeout: Duration,
    mut pred: impl FnMut(&Value) -> bool,
) -> Result<Value, String> {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    loop {
        while let Ok(ev) = rx.try_recv() {
            if pred(&ev) {
                return Ok(ev);
            }
            seen.push(ev);
        }
        visual.run_until_parked();
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(format!(
                "timed out waiting for {what}; seen events: {seen:?}"
            ));
        };
        let wait = remaining.min(Duration::from_millis(25));
        match rx.recv_timeout(wait) {
            Ok(ev) => {
                if pred(&ev) {
                    return Ok(ev);
                }
                seen.push(ev);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(err) => {
                return Err(format!(
                    "causal event channel closed while waiting for {what}: {err}; seen: {seen:?}"
                ));
            }
        }
    }
}

/// Simulate a native Codex turn with a preview, a completed Read, and a final reply.
pub(crate) fn codex_script() -> String {
    let thread = "01a162ee-5ba3-7400-be98-4eb69d75fead";
    sorcar_so::testing::script(&[
        json!({"expect":"initialize","respond":{"userAgent":"test","codexHome":"/h","platformFamily":"unix","platformOs":"linux"}}),
        json!({"expect":"initialized"}),
        json!({"expect":"thread/start","respond":{"thread":{"id":thread}}}),
        json!({"expect":"turn/start","respond":{"turn":{"id":"t1","status":"inProgress"}}}),
        json!({"send":{"method":"item/agentMessage/delta","params":{"turnId":"t1","itemId":"m1","delta":"Project "}}}),
        json!({"send":{"method":"item/started","params":{"item":{"type":"dynamicToolCall","id":"read","tool":"Read","status":"inProgress"}}}}),
        json!({"send":{"method":"item/completed","params":{"item":{"type":"dynamicToolCall","id":"read","tool":"Read","status":"completed","success":true}}}}),
        json!({"send":{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m1","text":"Project summary.","phase":"final_answer"}}}}),
        json!({"send":{"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"t1","status":"completed","items":[]}}}}),
    ])
}
