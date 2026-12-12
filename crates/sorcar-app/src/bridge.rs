//! [`RpcBridge`]: the UI's [`RuntimeBridge`] over the embedded runtime's IPC socket.
use std::sync::mpsc::{Receiver, channel};

use serde_json::Value;
use sorcar_rpc::client::{CallOptions, Client};
use sorcar_rpc::discovery;
use sorcar_rpc::profile::Profile;
use sorcar_ui::model::bridge::{BridgeError, RuntimeBridge};

/// A JSON-RPC client to the runtime of `profile`, driven by its own small tokio runtime.
pub(crate) struct RpcBridge {
    tokio: tokio::runtime::Runtime,
    client: Client,
}

impl RpcBridge {
    /// Connects to the live runtime recorded in the profile's `runtime.json`.
    pub(crate) fn connect(profile: &Profile) -> Result<Self, String> {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("sorcar-ui-rpc")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let info = discovery::read_live(profile).map_err(|e| e.message)?;
        let client = tokio
            .block_on(Client::connect(&info))
            .map_err(|e| e.message)?;
        Ok(Self { tokio, client })
    }
}

impl RuntimeBridge for RpcBridge {
    fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        self.tokio
            .block_on(self.client.call(method, params, CallOptions::default()))
            .map_err(|e| BridgeError::new(e.code, e.message))
    }

    fn subscribe(&self, topic: &str) -> Receiver<Value> {
        let (tx, rx) = channel();
        match self.tokio.block_on(self.client.subscribe(topic, None)) {
            Ok(mut sub) => {
                self.tokio.spawn(async move {
                    while let Some(event) = sub.recv().await {
                        let data = event.params.get("data").cloned().unwrap_or(Value::Null);
                        if tx.send(data).is_err() {
                            break;
                        }
                    }
                });
            }
            Err(error) => eprintln!("sorcar: subscribe to {topic} failed: {}", error.message),
        }
        rx
    }
}
