//! Topic-based event publish/subscribe bus with per-connection lifecycle cleanup.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::proto::{ErrorCode, Notification, Response, RpcError};
use crate::registry::{CallContext, Registry};

#[derive(Debug)]
pub(crate) enum Outbound {
    Response(Response),
    Notification(Notification),
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectionSink {
    pub(crate) conn_id: u64,
    pub(crate) tx: mpsc::UnboundedSender<Outbound>,
}

#[derive(Debug, Clone)]
enum SubscriberSink {
    Connection {
        conn_id: u64,
        tx: mpsc::UnboundedSender<Outbound>,
    },
    Local {
        tx: mpsc::UnboundedSender<Notification>,
    },
}

impl SubscriberSink {
    fn send(&self, notif: Notification) -> bool {
        match self {
            SubscriberSink::Connection { tx, .. } => tx.send(Outbound::Notification(notif)).is_ok(),
            SubscriberSink::Local { tx } => tx.send(notif).is_ok(),
        }
    }

    fn conn_id(&self) -> Option<u64> {
        match self {
            SubscriberSink::Connection { conn_id, .. } => Some(*conn_id),
            SubscriberSink::Local { .. } => None,
        }
    }
}

#[derive(Debug)]
struct Subscription {
    id: String,
    topic: String,
    filter: Option<Map<String, Value>>,
    sink: SubscriberSink,
}

#[derive(Debug, Default)]
struct EventBusInner {
    next_id: AtomicU64,
    subs: Mutex<Vec<Subscription>>,
}

/// Shared publish/subscribe event bus for runtime notifications.
#[derive(Debug, Clone, Default)]
pub struct EventBus {
    inner: Arc<EventBusInner>,
}

impl EventBus {
    /// Creates a new empty [`EventBus`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes an event on `topic` with `data` to all matching subscribers.
    pub fn publish(&self, topic: &str, data: Value) {
        let Ok(mut subs) = self.inner.subs.lock() else {
            return;
        };
        subs.retain(|sub| {
            if sub.topic != topic || !matches_filter(sub.filter.as_ref(), &data) {
                return true;
            }
            let notif = Notification::new(
                "event",
                json!({
                    "subscriptionId": sub.id,
                    "topic": topic,
                    "data": data,
                }),
            );
            sub.sink.send(notif)
        });
    }

    /// Subscribes an in-process consumer to `topic` with an optional exact-match `filter`.
    ///
    /// Dropping the returned receiver automatically prunes the subscription on next publish,
    /// or [`EventBus::unsubscribe`] can remove it explicitly.
    pub fn subscribe_local(
        &self,
        topic: impl Into<String>,
        filter: Option<Map<String, Value>>,
    ) -> Result<(String, mpsc::UnboundedReceiver<Notification>), RpcError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let id = self.insert_subscription(topic.into(), filter, SubscriberSink::Local { tx })?;
        Ok((id, rx))
    }

    /// Removes a subscription by ID, returning `true` if one existed.
    pub fn unsubscribe(&self, subscription_id: &str) -> bool {
        let Ok(mut subs) = self.inner.subs.lock() else {
            return false;
        };
        let before = subs.len();
        subs.retain(|s| s.id != subscription_id);
        subs.len() != before
    }

    pub(crate) fn subscribe_connection(
        &self,
        conn_id: u64,
        tx: mpsc::UnboundedSender<Outbound>,
        topic: String,
        filter: Option<Map<String, Value>>,
    ) -> Result<String, RpcError> {
        self.insert_subscription(topic, filter, SubscriberSink::Connection { conn_id, tx })
    }

    pub(crate) fn unsubscribe_connection(
        &self,
        conn_id: Option<u64>,
        subscription_id: &str,
    ) -> bool {
        let Ok(mut subs) = self.inner.subs.lock() else {
            return false;
        };
        let before = subs.len();
        subs.retain(|s| {
            if s.id != subscription_id {
                return true;
            }
            match (conn_id, s.sink.conn_id()) {
                (Some(caller), Some(owner)) => caller != owner,
                (None, None) => false,
                (Some(_), None) => true,
                (None, Some(_)) => false,
            }
        });
        subs.len() != before
    }

    pub(crate) fn remove_connection(&self, conn_id: u64) {
        if let Ok(mut subs) = self.inner.subs.lock() {
            subs.retain(|s| s.sink.conn_id() != Some(conn_id));
        }
    }

    fn insert_subscription(
        &self,
        topic: String,
        filter: Option<Map<String, Value>>,
        sink: SubscriberSink,
    ) -> Result<String, RpcError> {
        let seq = self.inner.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("sub-{seq}");
        let mut subs = self
            .inner
            .subs
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "Event bus lock poisoned"))?;
        subs.push(Subscription {
            id: id.clone(),
            topic,
            filter,
            sink,
        });
        Ok(id)
    }
}

fn matches_filter(filter: Option<&Map<String, Value>>, data: &Value) -> bool {
    let Some(filter_map) = filter else {
        return true;
    };
    if filter_map.is_empty() {
        return true;
    }
    let Some(data_map) = data.as_object() else {
        return false;
    };
    filter_map
        .iter()
        .all(|(key, expected)| data_map.get(key) == Some(expected))
}

/// Registers built-in `events.subscribe` and `events.unsubscribe` RPC methods and the
/// `"events.v1"` capability on `registry`.
pub fn register_event_methods(registry: &mut Registry) -> Result<(), RpcError> {
    registry.add_capability("events.v1");

    registry.register(
        "events.subscribe",
        |ctx: CallContext, params: Value| async move {
            let sink = ctx.connection_sink().cloned().ok_or_else(|| {
                RpcError::new(
                    ErrorCode::InvalidRequest,
                    "events.subscribe requires an IPC client connection",
                )
            })?;

            let topic = params
                .get("topic")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    RpcError::new(ErrorCode::InvalidParams, "Missing or empty 'topic' string")
                })?
                .to_string();

            let filter = match params.get("filter") {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map.clone()),
                Some(_) => {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        "'filter' must be an object when provided",
                    ));
                }
            };

            let sub_id = ctx
                .events()
                .subscribe_connection(sink.conn_id, sink.tx, topic, filter)?;
            Ok(json!({ "subscriptionId": sub_id }))
        },
    )?;

    registry.register(
        "events.unsubscribe",
        |ctx: CallContext, params: Value| async move {
            let sub_id = params
                .get("subscriptionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    RpcError::new(
                        ErrorCode::InvalidParams,
                        "Missing or empty 'subscriptionId' string",
                    )
                })?;

            let conn_id = ctx.connection_sink().map(|s| s.conn_id);
            if ctx.events().unsubscribe_connection(conn_id, sub_id) {
                Ok(json!({ "unsubscribed": true }))
            } else {
                Err(RpcError::new(
                    ErrorCode::NotFound,
                    format!("Unknown subscription: {sub_id}"),
                ))
            }
        },
    )?;

    Ok(())
}
