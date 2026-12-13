//! Concurrent JSON-RPC 2.0 connection server and request execution loop.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use crate::events::{ConnectionSink, Outbound};
use crate::framing::{self, Frame, LineReader};
use crate::proto::{ErrorCode, Notification, Request, Response, RpcError};
use crate::registry::wait_true;
use crate::transport::{BoxedStream, Listener};

pub use crate::events::{EventBus, register_event_methods};
pub use crate::registry::{CallContext, Handler, HandlerFuture, Registry, RpcModule};

/// Configuration for [`Server::serve`].
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Runtime ID placed in `_meta.runtimeId` on every response.
    pub runtime_id: String,
    /// Required authentication token checked against top-level `authToken`.
    pub auth_token: String,
    /// Interval between `$/keepalive` notifications while a request is in flight.
    pub keepalive_interval: Duration,
}

impl ServerConfig {
    /// Creates a [`ServerConfig`] with the default 15-second keepalive interval.
    pub fn new(runtime_id: impl Into<String>, auth_token: impl Into<String>) -> Self {
        Self {
            runtime_id: runtime_id.into(),
            auth_token: auth_token.into(),
            keepalive_interval: Duration::from_secs(15),
        }
    }
}

/// JSON-RPC 2.0 server loop over a local IPC [`Listener`].
pub struct Server;

impl Server {
    /// Accepts IPC connections and serves requests concurrently until `shutdown` resolves.
    pub async fn serve<F>(
        mut listener: Listener,
        registry: Arc<Registry>,
        config: ServerConfig,
        shutdown: F,
    ) -> Result<(), RpcError>
    where
        F: Future<Output = ()> + Send,
    {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut conn_tasks = JoinSet::new();
        let mut next_conn_id: u64 = 1;

        tokio::pin!(shutdown);

        loop {
            while conn_tasks.try_join_next().is_some() {}

            tokio::select! {
                biased;
                _ = &mut shutdown => {
                    let _ = shutdown_tx.send(true);
                    break;
                }
                accept_res = listener.accept() => {
                    match accept_res {
                        Ok(stream) => {
                            let conn_id = next_conn_id;
                            next_conn_id += 1;
                            let registry = Arc::clone(&registry);
                            let config = config.clone();
                            let conn_shutdown = shutdown_rx.clone();
                            conn_tasks.spawn(async move {
                                handle_connection(conn_id, stream, registry, config, conn_shutdown).await;
                            });
                        }
                        Err(_) => {
                            tokio::task::yield_now().await;
                        }
                    }
                }
            }
        }

        while conn_tasks.join_next().await.is_some() {}
        Ok(())
    }
}

async fn handle_connection(
    conn_id: u64,
    stream: BoxedStream,
    registry: Arc<Registry>,
    config: ServerConfig,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = LineReader::new(read_half);
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Outbound>();
    let conn_sink = ConnectionSink {
        conn_id,
        tx: out_tx.clone(),
    };

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let res = match msg {
                Outbound::Response(resp) => framing::write_json_line(&mut write_half, &resp).await,
                Outbound::Notification(notif) => {
                    framing::write_json_line(&mut write_half, &notif).await
                }
            };
            if res.is_err() {
                break;
            }
        }
    });

    let in_flight: Arc<Mutex<HashMap<String, watch::Sender<bool>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let mut req_tasks = JoinSet::new();

    loop {
        let frame = tokio::select! {
            biased;
            _ = wait_true(&mut shutdown_rx) => break,
            res = reader.read_frame() => match res {
                Ok(frame) => frame,
                Err(_) => break,
            },
        };

        match frame {
            Frame::Eof => break,
            Frame::TooLarge => {
                let resp = Response::err(
                    Value::Null,
                    RpcError::new(ErrorCode::RequestTooLarge, "Request exceeds 1 MiB limit"),
                    &config.runtime_id,
                );
                let _ = out_tx.send(Outbound::Response(resp));
            }
            Frame::Line(line) => {
                while req_tasks.try_join_next().is_some() {}
                dispatch_line(DispatchParams {
                    line: &line,
                    registry: &registry,
                    config: &config,
                    conn_sink: &conn_sink,
                    out_tx: &out_tx,
                    in_flight: &in_flight,
                    shutdown_rx: &shutdown_rx,
                    req_tasks: &mut req_tasks,
                });
            }
        }
    }

    registry.events().remove_connection(conn_id);
    if let Ok(mut map) = in_flight.lock() {
        for (_id, tx) in map.drain() {
            let _ = tx.send(true);
        }
    }
    req_tasks.abort_all();
    while req_tasks.join_next().await.is_some() {}
    drop(conn_sink);
    drop(out_tx);
    let _ = writer_task.await;
}

struct DispatchParams<'a> {
    line: &'a str,
    registry: &'a Arc<Registry>,
    config: &'a ServerConfig,
    conn_sink: &'a ConnectionSink,
    out_tx: &'a mpsc::UnboundedSender<Outbound>,
    in_flight: &'a Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    shutdown_rx: &'a watch::Receiver<bool>,
    req_tasks: &'a mut JoinSet<()>,
}

#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn dispatch_line(p: DispatchParams<'_>) {
    let raw: Value = match serde_json::from_str(p.line) {
        Ok(val) => val,
        Err(_) => {
            let resp = Response::err(
                Value::Null,
                RpcError::new(ErrorCode::ParseError, "Invalid JSON"),
                &p.config.runtime_id,
            );
            let _ = p.out_tx.send(Outbound::Response(resp));
            return;
        }
    };

    let reply_id_on_err = raw.get("id").cloned().unwrap_or(Value::Null);
    if !raw.is_object() {
        let resp = Response::err(
            Value::Null,
            RpcError::new(ErrorCode::InvalidRequest, "Request must be a JSON object"),
            &p.config.runtime_id,
        );
        let _ = p.out_tx.send(Outbound::Response(resp));
        return;
    }

    let req: Request = match serde_json::from_value(raw) {
        Ok(r) => r,
        Err(_) => {
            let resp = Response::err(
                reply_id_on_err,
                RpcError::new(ErrorCode::InvalidRequest, "Invalid JSON-RPC request"),
                &p.config.runtime_id,
            );
            let _ = p.out_tx.send(Outbound::Response(resp));
            return;
        }
    };

    if req.jsonrpc != "2.0" || req.method.is_empty() {
        let resp = Response::err(
            req.id.unwrap_or(Value::Null),
            RpcError::new(
                ErrorCode::InvalidRequest,
                "Invalid JSON-RPC version or empty method",
            ),
            &p.config.runtime_id,
        );
        let _ = p.out_tx.send(Outbound::Response(resp));
        return;
    }

    match req.auth_token.as_deref() {
        None => {
            if let Some(id) = req.id {
                let resp = Response::err(
                    id,
                    RpcError::new(ErrorCode::Unauthorized, "Missing auth token"),
                    &p.config.runtime_id,
                );
                let _ = p.out_tx.send(Outbound::Response(resp));
            }
            return;
        }
        Some(tok) if tok != p.config.auth_token => {
            if let Some(id) = req.id {
                let resp = Response::err(
                    id,
                    RpcError::new(ErrorCode::Unauthorized, "Invalid auth token"),
                    &p.config.runtime_id,
                );
                let _ = p.out_tx.send(Outbound::Response(resp));
            }
            return;
        }
        Some(_) => {}
    }

    if req.method == "$/cancel_request" {
        handle_cancel_request(req.id, &req.params, p.config, p.out_tx, p.in_flight);
        return;
    }

    let Some(id) = req.id else {
        let registry = Arc::clone(p.registry);
        let runtime_id = p.config.runtime_id.clone();
        let conn_sink = p.conn_sink.clone();
        let (_tx, cancel_rx) = watch::channel(false);
        let ctx = CallContext::new(
            runtime_id,
            None,
            registry.events(),
            cancel_rx,
            Some(conn_sink),
        );
        p.req_tasks.spawn(async move {
            let _ = registry.call(ctx, &req.method, req.params).await;
        });
        return;
    };

    let key = id_key(&id);
    let (cancel_tx, cancel_rx) = watch::channel(false);
    {
        let Ok(mut map) = p.in_flight.lock() else {
            let resp = Response::err(
                id,
                RpcError::new(ErrorCode::Internal, "In-flight request map poisoned"),
                &p.config.runtime_id,
            );
            let _ = p.out_tx.send(Outbound::Response(resp));
            return;
        };
        if map.contains_key(&key) {
            let resp = Response::err(
                id,
                RpcError::new(ErrorCode::InvalidRequest, "Request id is already active"),
                &p.config.runtime_id,
            );
            let _ = p.out_tx.send(Outbound::Response(resp));
            return;
        }
        map.insert(key.clone(), cancel_tx);
    }

    let registry = Arc::clone(p.registry);
    let runtime_id = p.config.runtime_id.clone();
    let keepalive_interval = p.config.keepalive_interval;
    let conn_sink = p.conn_sink.clone();
    let out_tx = p.out_tx.clone();
    let in_flight = Arc::clone(p.in_flight);
    let shutdown_rx = p.shutdown_rx.clone();

    p.req_tasks.spawn(async move {
        run_request_task(RequestTask {
            id,
            key,
            method: req.method,
            params: req.params,
            registry,
            runtime_id,
            keepalive_interval,
            conn_sink,
            out_tx,
            in_flight,
            cancel_rx,
            shutdown_rx,
        })
        .await;
    });
}

fn handle_cancel_request(
    req_id: Option<Value>,
    params: &Value,
    config: &ServerConfig,
    out_tx: &mpsc::UnboundedSender<Outbound>,
    in_flight: &Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
) {
    let Some(target) = params.get("id").filter(|v| !v.is_null()) else {
        if let Some(id) = req_id {
            let resp = Response::err(
                id,
                RpcError::new(ErrorCode::InvalidParams, "Missing target request 'id'"),
                &config.runtime_id,
            );
            let _ = out_tx.send(Outbound::Response(resp));
        }
        return;
    };

    let key = id_key(target);
    let tx = in_flight.lock().ok().and_then(|mut map| map.remove(&key));
    let cancelled = if let Some(cancel_tx) = tx {
        let _ = cancel_tx.send(true);
        true
    } else {
        false
    };

    if let Some(id) = req_id {
        let resp = Response::ok(id, json!({ "cancelled": cancelled }), &config.runtime_id);
        let _ = out_tx.send(Outbound::Response(resp));
    }
}

struct RequestTask {
    id: Value,
    key: String,
    method: String,
    params: Value,
    registry: Arc<Registry>,
    runtime_id: String,
    keepalive_interval: Duration,
    conn_sink: ConnectionSink,
    out_tx: mpsc::UnboundedSender<Outbound>,
    in_flight: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
}

enum TaskOutcome {
    Finished(Result<Value, RpcError>),
    Cancelled,
    Shutdown,
}

async fn run_request_task(mut t: RequestTask) {
    let guard = InFlightGuard {
        key: t.key.clone(),
        in_flight: Arc::clone(&t.in_flight),
    };

    let interval_dur = t.keepalive_interval.max(Duration::from_millis(1));
    let start = tokio::time::Instant::now() + interval_dur;
    let mut keepalive = tokio::time::interval_at(start, interval_dur);
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let outcome = {
        let ctx = CallContext::new(
            t.runtime_id.clone(),
            Some(t.id.clone()),
            t.registry.events(),
            t.cancel_rx.clone(),
            Some(t.conn_sink),
        );
        let fut = t.registry.call(ctx, &t.method, t.params);
        tokio::pin!(fut);

        loop {
            tokio::select! {
                biased;
                _ = wait_true(&mut t.cancel_rx) => break TaskOutcome::Cancelled,
                _ = wait_true(&mut t.shutdown_rx) => break TaskOutcome::Shutdown,
                result = &mut fut => break TaskOutcome::Finished(result),
                _ = keepalive.tick() => {
                    let notif = Notification::new("$/keepalive", json!({ "id": &t.id }));
                    let _ = t.out_tx.send(Outbound::Notification(notif));
                }
            }
        }
    };
    drop(guard);

    match outcome {
        TaskOutcome::Finished(Ok(val)) => {
            let resp = Response::ok(t.id, val, &t.runtime_id);
            let _ = t.out_tx.send(Outbound::Response(resp));
        }
        TaskOutcome::Finished(Err(err)) => {
            let resp = Response::err(t.id, err, &t.runtime_id);
            let _ = t.out_tx.send(Outbound::Response(resp));
        }
        TaskOutcome::Cancelled => {
            let resp = Response::err(
                t.id,
                RpcError::new(ErrorCode::Cancelled, "Request cancelled"),
                &t.runtime_id,
            );
            let _ = t.out_tx.send(Outbound::Response(resp));
        }
        TaskOutcome::Shutdown => {}
    }
}

struct InFlightGuard {
    key: String,
    in_flight: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.in_flight.lock() {
            map.remove(&self.key);
        }
    }
}

pub(crate) fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_else(|_| "null".to_string())
}
