//! Runtime fixture shared by GPUI journeys and daemon integration tests.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use serde_json::Value;
use sorcar_rpc::profile::Profile;
use sorcar_runtime::{LocalClient, RuntimeBuilder, RuntimeHandle, ptyd_endpoint};
use sorcar_terminal::daemon::{SpecBuilder, serve};
use sorcar_terminal::protocol::SpawnRequest;
use sorcar_terminal::session::SpawnSpec;
use std::time::Duration;
use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

use crate::model::bridge::{BridgeCall, BridgeError, RuntimeBridge, SharedBridge};
use crate::model::terminal::TerminalHost;

struct TestBridge {
    tokio: Handle,
    client: LocalClient,
}

impl RuntimeBridge for TestBridge {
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

    fn subscribe(&self, _topic: &str) -> Receiver<Value> {
        channel().1
    }
}

pub(crate) fn bridge(tokio: Handle, runtime: &RuntimeHandle) -> SharedBridge {
    Arc::new(TestBridge {
        tokio,
        client: runtime.local_client(),
    })
}

pub(crate) struct TestRuntime {
    pub(crate) tokio: Runtime,
    pub(crate) bridge: SharedBridge,
    runtime: Option<RuntimeHandle>,
}

impl TestRuntime {
    pub(crate) fn start(directory: &Path) -> Self {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .expect("test executor");
        let runtime = tokio
            .block_on(async {
                RuntimeBuilder::new(Profile::at(directory))
                    .with_workspaces()?
                    .with_terminals()?
                    .start()
                    .await
            })
            .expect("embedded test runtime");
        Self {
            bridge: bridge(tokio.handle().clone(), &runtime),
            runtime: Some(runtime),
            tokio,
        }
    }
}

impl Drop for TestRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            self.tokio
                .block_on(runtime.shutdown())
                .expect("runtime shutdown");
        }
    }
}

pub(crate) async fn start_ptyd(
    directory: &Path,
    bridge: SharedBridge,
) -> (Arc<TerminalHost>, JoinHandle<std::io::Result<()>>) {
    let builder: Box<SpecBuilder> = Box::new(|request: &SpawnRequest| {
        let program = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        Ok(SpawnSpec {
            program: program.to_owned(),
            args: Vec::new(),
            cwd: request.cwd.clone(),
            env: std::env::vars().collect(),
            cols: request.cols,
            rows: request.rows,
            startup_command: None,
            ready_timeout: Duration::from_secs(1),
        })
    });
    let endpoint = ptyd_endpoint(directory);
    let server_endpoint = endpoint.clone();
    let server = tokio::spawn(async move { serve(&server_endpoint, builder).await });
    let handle = Handle::current();
    let host = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(host) =
                TerminalHost::new(endpoint.clone(), handle.clone(), bridge.clone()).await
            {
                break host;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("terminal daemon ready");
    assert_eq!(host.runtime_handle().id(), handle.id());
    (host, server)
}
