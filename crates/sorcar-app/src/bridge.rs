//! GPUI bridge to the embedded runtime.
use std::sync::mpsc::{Receiver, channel};

use serde_json::Value;
use sorcar_runtime::LocalClient;
use sorcar_ui::model::bridge::{BridgeCall, BridgeError, RuntimeBridge};
use tokio::runtime::Handle;

/// Calls the same registry as IPC clients on the app's Tokio executor.
pub(crate) struct LocalBridge {
    tokio: Handle,
    client: LocalClient,
}

impl LocalBridge {
    pub(crate) fn new(tokio: Handle, client: LocalClient) -> Self {
        Self { tokio, client }
    }
}

impl RuntimeBridge for LocalBridge {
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
        let events = self.client.events();
        match events.subscribe_local(topic, None) {
            Ok((id, mut sub)) => {
                self.tokio.spawn(async move {
                    while let Some(event) = sub.recv().await {
                        let data = event.params.get("data").cloned().unwrap_or(Value::Null);
                        if tx.send(data).is_err() {
                            break;
                        }
                    }
                    events.unsubscribe(&id);
                });
            }
            Err(error) => eprintln!("sorcar: subscribe to {topic} failed: {}", error.message),
        }
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sorcar_rpc::profile::Profile;

    #[test]
    fn workspace_commands_and_events_use_the_embedded_registry() {
        let profile = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let runtime = crate::runtime::EmbeddedRuntime::start(Profile::at(profile.path())).unwrap();
        let bridge = LocalBridge::new(runtime.tokio().clone(), runtime.client());
        let events = bridge.subscribe("workspace.changed");
        let added = bridge
            .call(
                "project.add",
                json!({"path": project.path(), "kind": "folder"}),
            )
            .unwrap();
        let id = added["workspaces"][0]["id"].as_str().unwrap();
        bridge
            .call("workspace.switch", json!({"workspace": format!("id:{id}")}))
            .unwrap();
        let changed = events
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        assert_eq!(changed, json!({"id": id, "change": "switched"}));
        assert_eq!(bridge.call("workspace.show", json!({})).unwrap()["id"], id);
        runtime.shutdown();
    }
}
