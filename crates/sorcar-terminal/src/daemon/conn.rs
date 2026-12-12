//! One client connection: requests in, responses and subscribed terminal events out.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

use super::Daemon;
use super::registry::{attach, close_session, error, internal};
use crate::input::encode_send_request;
use crate::protocol::{
    ClientMessage, ConnReader, ConnWriter, ErrorBody, ErrorCode, Event, PROTOCOL_VERSION, Request,
    Response, ServerMessage, read_frame, write_frame,
};
use crate::session::SessionError;

/// Grace period used when shutdown kills every terminal.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// Serves one connection until the client disconnects.
pub(crate) async fn serve(daemon: Arc<Daemon>, mut reader: ConnReader, mut writer: ConnWriter) {
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMessage>();
    let write_task = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if write_frame(&mut writer, &message).await.is_err() {
                break;
            }
        }
    });
    let mut forwarders: HashMap<String, JoinHandle<()>> = HashMap::new();
    let mut stop = false;
    while let Ok(Some(ClientMessage::Request { id, request })) =
        read_frame::<ClientMessage>(&mut reader).await
    {
        let shutdown = matches!(request, Request::Shutdown { .. });
        let result = handle(&daemon, request, &tx, id, &mut forwarders).await;
        if let Some(result) = result {
            stop = shutdown && result.is_ok();
            if tx.send(ServerMessage::Response { id, result }).is_err() || stop {
                break;
            }
        }
    }
    for (_, task) in forwarders {
        task.abort();
    }
    drop(tx);
    let _ = write_task.await;
    // Stop only after the shutdown reply is on the wire.
    if stop {
        daemon.stop.notify_one();
    }
}

/// Handles one request. Returns `None` when the response was already queued (attach).
async fn handle(
    daemon: &Arc<Daemon>,
    request: Request,
    tx: &mpsc::UnboundedSender<ServerMessage>,
    id: u64,
    forwarders: &mut HashMap<String, JoinHandle<()>>,
) -> Option<Result<Response, ErrorBody>> {
    let result = match request {
        Request::Hello { protocol } => hello(protocol),
        Request::Spawn(spawn) => daemon
            .registry()
            .and_then(|mut r| r.spawn(&spawn, daemon.builder.as_ref()))
            .map(|info| Response::Spawned { info }),
        Request::Attach { handle, cursor } => {
            let attached = daemon
                .terminal(&handle)
                .and_then(|terminal| attach(&terminal, cursor));
            match attached {
                Ok((info, read, receiver)) => {
                    // Queue the response before any forwarded event, so events follow the
                    // scrollback in order.
                    let response = Response::Attached {
                        info,
                        scrollback: read.data,
                        next_cursor: read.next_cursor,
                        truncated: read.truncated,
                    };
                    let _ = tx.send(ServerMessage::Response {
                        id,
                        result: Ok(response),
                    });
                    let task = tokio::spawn(forward(handle.clone(), receiver, tx.clone()));
                    if let Some(old) = forwarders.insert(handle, task) {
                        old.abort();
                    }
                    return None;
                }
                Err(e) => Err(e),
            }
        }
        Request::Detach { handle } => {
            if let Some(task) = forwarders.remove(&handle) {
                task.abort();
            }
            Ok(Response::Ok)
        }
        Request::Write { handle, data } => write(daemon, &handle, &data),
        Request::Send {
            handle,
            text,
            enter,
        } => write(
            daemon,
            &handle,
            &encode_send_request(text.as_deref(), enter),
        ),
        Request::Resize { handle, cols, rows } => resize(daemon, &handle, cols, rows),
        Request::Read { handle, cursor } => daemon.terminal(&handle).and_then(|t| {
            let read = t.lock()?.log.read(cursor);
            Ok(Response::Read {
                data: read.data,
                next_cursor: read.next_cursor,
                truncated: read.truncated,
            })
        }),
        Request::Close { handle, grace_ms } => {
            match daemon.registry().and_then(|mut r| r.close(&handle)) {
                Ok(terminal) => {
                    if let Some(task) = forwarders.remove(&handle) {
                        task.abort();
                    }
                    close_session(terminal, Duration::from_millis(grace_ms)).await;
                    Ok(Response::Ok)
                }
                Err(e) => Err(e),
            }
        }
        Request::List => daemon.registry().and_then(|r| {
            let terminals = r
                .all()
                .iter()
                .map(|t| t.info())
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Response::List { terminals })
        }),
        Request::Snapshot { handle } => daemon.terminal(&handle).and_then(|t| {
            let snapshot = t.lock()?.emulator.snapshot();
            serde_json::to_value(snapshot)
                .map(|snapshot| Response::Snapshot { snapshot })
                .map_err(|e| internal(&e.to_string()))
        }),
        Request::Shutdown { kill_all } => shutdown(daemon, kill_all).await,
    };
    Some(result)
}

fn hello(protocol: u32) -> Result<Response, ErrorBody> {
    if protocol != PROTOCOL_VERSION {
        return Err(error(
            ErrorCode::InvalidRequest,
            format!("protocol {protocol} unsupported; daemon speaks {PROTOCOL_VERSION}"),
        ));
    }
    Ok(Response::Hello {
        protocol: PROTOCOL_VERSION,
        daemon_pid: std::process::id(),
    })
}

fn write(daemon: &Daemon, handle: &str, data: &[u8]) -> Result<Response, ErrorBody> {
    let terminal = daemon.terminal(handle)?;
    match terminal.session.write(data) {
        Ok(bytes_written) => Ok(Response::Written { bytes_written }),
        Err(SessionError::Exited) => Err(error(
            ErrorCode::Exited,
            format!("terminal {handle} has exited; input refused"),
        )),
        Err(e) => Err(internal(&e.to_string())),
    }
}

fn resize(daemon: &Daemon, handle: &str, cols: u16, rows: u16) -> Result<Response, ErrorBody> {
    let terminal = daemon.terminal(handle)?;
    terminal
        .session
        .resize(cols, rows)
        .map_err(|e| internal(&e.to_string()))?;
    let mut state = terminal.lock()?;
    state.emulator.resize(cols.into(), rows.into());
    state.info.cols = cols;
    state.info.rows = rows;
    Ok(Response::Ok)
}

/// `kill_all` ("quit completely") closes every terminal and stops the daemon. Without it the
/// daemon only stops when no terminal is running, so a plain UI exit never kills shells.
async fn shutdown(daemon: &Arc<Daemon>, kill_all: bool) -> Result<Response, ErrorBody> {
    let terminals = {
        let mut registry = daemon.registry()?;
        if !kill_all && registry.live_count() > 0 {
            return Err(error(
                ErrorCode::InvalidRequest,
                "terminals are still running; use kill_all to quit completely",
            ));
        }
        registry.drain()
    };
    let closes = terminals
        .into_iter()
        .map(|t| tokio::spawn(close_session(t, SHUTDOWN_GRACE)));
    for close in closes {
        let _ = close.await;
    }
    Ok(Response::Ok)
}

async fn forward(
    handle: String,
    mut receiver: broadcast::Receiver<Event>,
    tx: mpsc::UnboundedSender<ServerMessage>,
) {
    loop {
        match receiver.recv().await {
            Ok(event) => {
                let message = ServerMessage::Event {
                    handle: handle.clone(),
                    event,
                };
                if tx.send(message).is_err() {
                    break;
                }
            }
            // A slow client skipped events; it can resync with Read from its last cursor.
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}
