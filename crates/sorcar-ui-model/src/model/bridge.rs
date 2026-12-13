//! [`RuntimeBridge`]: how views reach the sorcar runtime (JSON-RPC methods and event topics).
//!
//! The app implements it over the embedded runtime's IPC socket; tests use [`FakeBridge`].
//! Calls block, so views run them on gpui's background executor.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::{future::Future, pin::Pin};

use serde_json::Value;

/// A failed runtime call: the JSON-RPC error code and message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct BridgeError {
    /// JSON-RPC error code (SO's codes pass through unchanged).
    pub code: i64,
    /// Human-readable message, shown to the user as is.
    pub message: String,
}

impl BridgeError {
    /// Builds an error from a code and message.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// A runtime call that can be awaited on the application's executor.
pub type BridgeCall<'a> = Pin<Box<dyn Future<Output = Result<Value, BridgeError>> + Send + 'a>>;

/// Access to the runtime from the UI.
pub trait RuntimeBridge: Send + Sync + 'static {
    /// Calls `method` with `params` and waits for the reply.
    fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError>;
    /// Calls a method from an async worker without occupying a blocking Tokio thread.
    fn call_async<'a>(&'a self, method: &'a str, params: Value) -> BridgeCall<'a> {
        Box::pin(async move { self.call(method, params) })
    }
    /// Subscribes to the event `topic` (`chat`, `account`, `orchestration`, ...). Each event's
    /// `data` payload arrives on the receiver; it closes when the bridge goes away.
    fn subscribe(&self, topic: &str) -> Receiver<Value>;
}

/// Shared handle to a bridge.
pub type SharedBridge = Arc<dyn RuntimeBridge>;

#[derive(Default)]
struct FakeState {
    replies: HashMap<String, VecDeque<Result<Value, BridgeError>>>,
    defaults: HashMap<String, Result<Value, BridgeError>>,
    calls: Vec<(String, Value)>,
    subscribers: HashMap<String, Vec<Sender<Value>>>,
}

/// Scripted in-memory bridge for view tests: replies per method, recorded calls, pushed events.
#[derive(Clone, Default)]
pub struct FakeBridge {
    state: Arc<Mutex<FakeState>>,
}

impl FakeBridge {
    /// An empty fake; unscripted methods reply `null`.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues one reply for `method` (used before the default).
    pub fn reply(&self, method: &str, reply: Result<Value, BridgeError>) {
        self.lock()
            .replies
            .entry(method.to_string())
            .or_default()
            .push_back(reply);
    }

    /// Sets the reply `method` returns whenever no queued reply is left.
    pub fn set_default(&self, method: &str, reply: Result<Value, BridgeError>) {
        self.lock().defaults.insert(method.to_string(), reply);
    }

    /// Every call made so far, in order.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.lock().calls.clone()
    }

    /// Calls made to `method`, in order.
    pub fn calls_to(&self, method: &str) -> Vec<Value> {
        self.lock()
            .calls
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Delivers `data` to every subscriber of `topic`.
    pub fn emit(&self, topic: &str, data: Value) {
        let mut state = self.lock();
        if let Some(subs) = state.subscribers.get_mut(topic) {
            subs.retain(|tx| tx.send(data.clone()).is_ok());
        }
    }
}

impl RuntimeBridge for FakeBridge {
    fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        let mut state = self.lock();
        state.calls.push((method.to_string(), params));
        if let Some(reply) = state.replies.get_mut(method).and_then(VecDeque::pop_front) {
            return reply;
        }
        state
            .defaults
            .get(method)
            .cloned()
            .unwrap_or(Ok(Value::Null))
    }

    fn subscribe(&self, topic: &str) -> Receiver<Value> {
        let (tx, rx) = channel();
        self.lock()
            .subscribers
            .entry(topic.to_string())
            .or_default()
            .push(tx);
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fake_bridge_replays_queued_then_default_and_records_calls() {
        let fake = FakeBridge::new();
        fake.reply("a", Ok(json!(1)));
        fake.set_default("a", Ok(json!(2)));
        assert_eq!(fake.call("a", json!({"x": 1})), Ok(json!(1)));
        assert_eq!(fake.call("a", json!({})), Ok(json!(2)));
        assert_eq!(fake.call("b", json!({})), Ok(Value::Null));
        assert_eq!(fake.calls_to("a").len(), 2);
        let rx = fake.subscribe("chat");
        fake.emit("chat", json!({"chatId": "c1"}));
        assert_eq!(rx.try_recv().unwrap(), json!({"chatId": "c1"}));
    }
}
