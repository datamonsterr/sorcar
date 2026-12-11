//! JSON-RPC 2.0 client with keepalive timeout reset, runtime-change detection, and events.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, broadcast, mpsc, oneshot};

use crate::discovery::RuntimeInfo;
use crate::framing::{Frame, LineReader};
use crate::proto::{ErrorCode, Notification, Request, Response, RpcError};
use crate::server::id_key;
use crate::transport;

/// Options controlling an individual [`Client::call`] invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallOptions {
    /// Maximum time to wait without a response or `$/keepalive` notification.
    pub timeout: Duration,
}

impl Default for CallOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
        }
    }
}

struct PendingCall {
    tx: oneshot::Sender<Response>,
    keepalive: Arc<Notify>,
}

/// Active event subscription returned by [`Client::subscribe`].
pub struct EventSubscription {
    id: String,
    rx: broadcast::Receiver<Notification>,
}

impl EventSubscription {
    /// Server-assigned subscription ID.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Waits for the next matching event notification, or `None` when the connection closes.
    pub async fn recv(&mut self) -> Option<Notification> {
        loop {
            match self.rx.recv().await {
                Ok(notif) => {
                    if notif.method == "event"
                        && notif.params.get("subscriptionId").and_then(Value::as_str)
                            == Some(self.id.as_str())
                    {
                        return Some(notif);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

/// Asynchronous JSON-RPC 2.0 client connected to a sorcar runtime.
pub struct Client {
    runtime_id: String,
    auth_token: String,
    next_id: AtomicU64,
    out_tx: mpsc::UnboundedSender<String>,
    pending: Arc<Mutex<HashMap<String, PendingCall>>>,
    notifications: broadcast::Sender<Notification>,
    closed: Arc<AtomicBool>,
    reader_task: tokio::task::JoinHandle<()>,
    writer_task: tokio::task::JoinHandle<()>,
}

impl Client {
    /// Connects to the runtime described by `info`.
    ///
    /// Fails with [`ErrorCode::RuntimeUnavailable`] and `"Cannot reach the sorcar runtime"` if
    /// the IPC endpoint cannot be reached.
    pub async fn connect(info: &RuntimeInfo) -> Result<Self, RpcError> {
        let stream = transport::connect(&info.endpoint).await?;
        let (read_half, mut write_half) = tokio::io::split(stream);

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<Mutex<HashMap<String, PendingCall>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (notifications, _) = broadcast::channel::<Notification>(256);
        let closed = Arc::new(AtomicBool::new(false));

        let writer_closed = Arc::clone(&closed);
        let writer_task = tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if tokio::io::AsyncWriteExt::write_all(&mut write_half, line.as_bytes())
                    .await
                    .is_err()
                    || tokio::io::AsyncWriteExt::flush(&mut write_half)
                        .await
                        .is_err()
                {
                    break;
                }
            }
            writer_closed.store(true, Ordering::Release);
        });

        let reader_pending = Arc::clone(&pending);
        let reader_notifs = notifications.clone();
        let reader_closed = Arc::clone(&closed);
        let reader_task = tokio::spawn(async move {
            let mut reader = LineReader::new(read_half);
            loop {
                match reader.read_frame().await {
                    Ok(Frame::Line(line)) => {
                        handle_incoming(&line, &reader_pending, &reader_notifs);
                    }
                    Ok(Frame::TooLarge) => continue,
                    Ok(Frame::Eof) | Err(_) => break,
                }
            }
            reader_closed.store(true, Ordering::Release);
            if let Ok(mut map) = reader_pending.lock() {
                map.clear();
            }
        });

        Ok(Self {
            runtime_id: info.runtime_id.clone(),
            auth_token: info.auth_token.clone(),
            next_id: AtomicU64::new(1),
            out_tx,
            pending,
            notifications,
            closed,
            reader_task,
            writer_task,
        })
    }

    /// Calls `method` with `params` using an auto-generated numeric request ID.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        options: CallOptions,
    ) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.call_with_id(Value::from(id), method, params, options)
            .await
    }

    /// Calls `method` with an explicit JSON-RPC request `id`.
    pub async fn call_with_id(
        &self,
        id: Value,
        method: &str,
        params: Value,
        options: CallOptions,
    ) -> Result<Value, RpcError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(RpcError::new(
                ErrorCode::RuntimeUnavailable,
                "Cannot reach the sorcar runtime",
            ));
        }

        let key = id_key(&id);
        let (tx, rx) = oneshot::channel();
        let keepalive = Arc::new(Notify::new());

        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| RpcError::new(ErrorCode::Internal, "Client pending map poisoned"))?;
            if map.contains_key(&key) {
                return Err(RpcError::new(
                    ErrorCode::InvalidRequest,
                    "Duplicate active client request id",
                ));
            }
            map.insert(
                key.clone(),
                PendingCall {
                    tx,
                    keepalive: Arc::clone(&keepalive),
                },
            );
        }

        let req = Request::new(Some(id), method, params, Some(self.auth_token.clone()));
        let mut line = serde_json::to_string(&req).map_err(|e| {
            self.remove_pending(&key);
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize request: {e}"),
            )
        })?;
        line.push('\n');

        if self.out_tx.send(line).is_err() {
            self.remove_pending(&key);
            return Err(RpcError::new(
                ErrorCode::RuntimeUnavailable,
                "Cannot reach the sorcar runtime",
            ));
        }

        let deadline = tokio::time::sleep(options.timeout);
        tokio::pin!(deadline);
        tokio::pin!(rx);

        loop {
            tokio::select! {
                res = &mut rx => {
                    match res {
                        Ok(resp) => {
                            if let Some(meta) = &resp.meta
                                && meta.runtime_id != self.runtime_id
                            {
                                return Err(RpcError::new(
                                    ErrorCode::RuntimeChanged,
                                    "The sorcar runtime changed while the request was in flight.",
                                ));
                            }
                            if let Some(err) = resp.error {
                                return Err(err);
                            }
                            return Ok(resp.result.unwrap_or(Value::Null));
                        }
                        Err(_) => {
                            return Err(RpcError::new(
                                ErrorCode::RuntimeUnavailable,
                                "Cannot reach the sorcar runtime",
                            ));
                        }
                    }
                }
                _ = keepalive.notified() => {
                    deadline
                        .as_mut()
                        .reset(tokio::time::Instant::now() + options.timeout);
                }
                _ = &mut deadline => {
                    self.remove_pending(&key);
                    return Err(RpcError::with_data(
                        ErrorCode::RuntimeTimeout,
                        format!("Request '{method}' timed out"),
                        json!({ "requestSent": true }),
                    ));
                }
            }
        }
    }

    /// Sends a `$/cancel_request` notification for the in-flight request `id`.
    pub fn cancel(&self, id: Value) -> Result<(), RpcError> {
        let req = Request::new(
            None,
            "$/cancel_request",
            json!({ "id": id }),
            Some(self.auth_token.clone()),
        );
        let mut line = serde_json::to_string(&req).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize cancel: {e}"),
            )
        })?;
        line.push('\n');
        self.out_tx.send(line).map_err(|_| {
            RpcError::new(
                ErrorCode::RuntimeUnavailable,
                "Cannot reach the sorcar runtime",
            )
        })
    }

    /// Returns a broadcast receiver for all non-keepalive server notifications.
    pub fn notifications(&self) -> broadcast::Receiver<Notification> {
        self.notifications.subscribe()
    }

    /// Subscribes to `topic` with an optional exact-match `filter` object.
    pub async fn subscribe(
        &self,
        topic: &str,
        filter: Option<Value>,
    ) -> Result<EventSubscription, RpcError> {
        let rx = self.notifications.subscribe();
        let params = match filter {
            Some(f) => json!({ "topic": topic, "filter": f }),
            None => json!({ "topic": topic }),
        };
        let res = self
            .call("events.subscribe", params, CallOptions::default())
            .await?;
        let id = res
            .get("subscriptionId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                RpcError::new(
                    ErrorCode::Internal,
                    "events.subscribe reply missing subscriptionId",
                )
            })?
            .to_string();
        Ok(EventSubscription { id, rx })
    }

    /// Unsubscribes an active `subscription_id` on the server.
    pub async fn unsubscribe(&self, subscription_id: &str) -> Result<(), RpcError> {
        self.call(
            "events.unsubscribe",
            json!({ "subscriptionId": subscription_id }),
            CallOptions::default(),
        )
        .await?;
        Ok(())
    }

    /// Writes a pre-serialized raw line onto the transport (intended for protocol tests).
    pub fn send_raw_line(&self, mut line: String) -> Result<(), RpcError> {
        if !line.ends_with('\n') {
            line.push('\n');
        }
        self.out_tx.send(line).map_err(|_| {
            RpcError::new(
                ErrorCode::RuntimeUnavailable,
                "Cannot reach the sorcar runtime",
            )
        })
    }

    /// Queries `status.get` with the default [`CallOptions`].
    pub async fn status(&self) -> Result<Value, RpcError> {
        self.call("status.get", json!({}), CallOptions::default())
            .await
    }

    fn remove_pending(&self, key: &str) {
        if let Ok(mut map) = self.pending.lock() {
            map.remove(key);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.reader_task.abort();
        self.writer_task.abort();
    }
}

/// Verifies that `status` advertises `cap`, returning [`ErrorCode::CapabilityMissing`] otherwise.
pub fn require_capability(status: &Value, cap: &str) -> Result<(), RpcError> {
    let has_cap = status
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|caps| caps.iter().any(|item| item.as_str() == Some(cap)));

    if has_cap {
        Ok(())
    } else {
        Err(RpcError::new(
            ErrorCode::CapabilityMissing,
            format!("The running sorcar runtime does not support {cap}; no effects were applied."),
        ))
    }
}

fn handle_incoming(
    line: &str,
    pending: &Arc<Mutex<HashMap<String, PendingCall>>>,
    notifications: &broadcast::Sender<Notification>,
) {
    let Ok(val) = serde_json::from_str::<Value>(line) else {
        return;
    };

    if val.get("method").is_some() && val.get("id").is_none_or(Value::is_null) {
        let Ok(notif) = serde_json::from_value::<Notification>(val) else {
            return;
        };
        if notif.method == "$/keepalive" {
            if let Some(target_id) = notif.params.get("id") {
                let key = id_key(target_id);
                if let Ok(map) = pending.lock()
                    && let Some(call) = map.get(&key)
                {
                    call.keepalive.notify_one();
                }
            }
        } else {
            let _ = notifications.send(notif);
        }
        return;
    }

    if let Ok(resp) = serde_json::from_value::<Response>(val) {
        let key = id_key(&resp.id);
        let call = pending.lock().ok().and_then(|mut map| map.remove(&key));
        if let Some(pending_call) = call {
            let _ = pending_call.tx.send(resp);
        }
    }
}
