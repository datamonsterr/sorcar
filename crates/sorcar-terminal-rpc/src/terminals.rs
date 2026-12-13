//! RPC handlers for `terminal.*` methods.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sorcar_core::WorkspaceId;
use sorcar_core::store::Store;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, Registry};
use sorcar_terminal::protocol::{SpawnRequest, TerminalInfo, TerminalState};
use uuid::Uuid;

use crate::errors::{
    core_to_rpc, invalid_params, opt_bool, opt_cwd, opt_str, opt_u64, opt_usize, params_object,
    require_str, require_u16,
};
use crate::selector::resolve_workspace;
use crate::{PtydHandle, run_blocking};

const TERMINAL_WORKSPACES_KEY: &str = "terminal.workspaces";
const CLOSE_GRACE: Duration = Duration::from_secs(2);
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TerminalWorkspaceEntry {
    workspace_id: WorkspaceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

type TerminalWorkspaceMap = BTreeMap<String, TerminalWorkspaceEntry>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalView {
    handle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<WorkspaceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    cwd: PathBuf,
}

impl TerminalView {
    fn from_info(info: TerminalInfo, entry: Option<&TerminalWorkspaceEntry>) -> Self {
        let (state, exit_code) = match info.state {
            TerminalState::Running => ("alive", None),
            TerminalState::Exited { code } => ("exited", code),
        };
        let workspace = entry.map(|e| e.workspace_id.clone());
        let title = entry.and_then(|e| e.title.clone()).or(info.title);
        Self {
            handle: info.handle,
            workspace,
            title,
            pid: info.pid,
            state,
            exit_code,
            cwd: info.cwd,
        }
    }
}

/// Registers all `terminal.*` RPC methods on `registry`.
pub(crate) fn register(
    registry: &mut Registry,
    store: &Arc<Mutex<Store>>,
    ptyd: &PtydHandle,
) -> Result<(), RpcError> {
    let s = Arc::clone(store);
    let p = ptyd.clone();
    registry.register("terminal.create", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        let ptyd = p.clone();
        async move { create(store, ptyd, params, ctx.is_local()).await }
    })?;

    let s = Arc::clone(store);
    let p = ptyd.clone();
    registry.register("terminal.list", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        let ptyd = p.clone();
        async move { list(store, ptyd, params).await }
    })?;

    let p = ptyd.clone();
    registry.register("terminal.send", move |ctx: CallContext, params: Value| {
        let ptyd = p.clone();
        async move { send(ptyd, params, ctx.is_local()).await }
    })?;

    let p = ptyd.clone();
    registry.register("terminal.read", move |_ctx: CallContext, params: Value| {
        let ptyd = p.clone();
        async move { read(ptyd, params).await }
    })?;

    let p = ptyd.clone();
    registry.register(
        "terminal.resize",
        move |_ctx: CallContext, params: Value| {
            let ptyd = p.clone();
            async move { resize(ptyd, params).await }
        },
    )?;

    let s = Arc::clone(store);
    let p = ptyd.clone();
    registry.register("terminal.close", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        let ptyd = p.clone();
        async move { close(store, ptyd, params).await }
    })?;

    let p = ptyd.clone();
    registry.register("terminal.wait", move |_ctx: CallContext, params: Value| {
        let ptyd = p.clone();
        async move { wait(ptyd, params).await }
    })?;

    Ok(())
}

fn load_mapping(store: &Store) -> Result<TerminalWorkspaceMap, RpcError> {
    store
        .get_app_state_json::<TerminalWorkspaceMap>(TERMINAL_WORKSPACES_KEY)
        .map_err(core_to_rpc)
        .map(Option::unwrap_or_default)
}

fn save_mapping(store: &Store, map: &TerminalWorkspaceMap) -> Result<(), RpcError> {
    store
        .set_app_state_json(TERMINAL_WORKSPACES_KEY, map)
        .map_err(core_to_rpc)
}

fn new_terminal_handle() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("term_{}", &hex[..12])
}

async fn create(
    store: Arc<Mutex<Store>>,
    ptyd: PtydHandle,
    params: Value,
    local: bool,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let workspace_sel = opt_str(&map, "workspace")?.map(str::to_string);
    let command = opt_str(&map, "command")?.map(str::to_string);
    let title = opt_str(&map, "title")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;
    let _keep_open = opt_bool(&map, "keep-open")?.or(opt_bool(&map, "keepOpen")?);

    // Desktop tabs may start before a project exists or restore a shell's last cwd.
    let directory = if local {
        opt_str(&map, "directory")?.map(PathBuf::from)
    } else {
        None
    };
    let (handle, cols, rows) = if local && directory.is_some() {
        (
            require_str(&map, "handle")?.to_owned(),
            require_u16(&map, "cols")?,
            require_u16(&map, "rows")?,
        )
    } else {
        (new_terminal_handle(), DEFAULT_COLS, DEFAULT_ROWS)
    };

    let store_resolve = Arc::clone(&store);
    let (directory, workspace_id) = run_blocking(move || {
        let guard = store_resolve
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        if let Some(directory) = directory {
            let id = match guard.resolve_workspace("current", Some(&directory)) {
                Ok(ws) => Some(ws.id),
                Err(err) if err.code() == sorcar_core::ErrorCode::NotFound => None,
                Err(err) => return Err(core_to_rpc(err)),
            };
            Ok((directory, id))
        } else {
            let ws = resolve_workspace(&guard, workspace_sel.as_deref(), cwd.as_deref())?;
            Ok((ws.path, Some(ws.id)))
        }
    })
    .await?;

    let req = SpawnRequest {
        handle: handle.clone(),
        program: None,
        args: None,
        cwd: directory,
        // `sorcar-terminal` sets SORCAR_TERMINAL_HANDLE from `handle`.
        env: BTreeMap::new(),
        cols,
        rows,
        startup_command: command,
    };

    let info = ptyd
        .call(move |client| {
            let req = req.clone();
            async move { client.spawn(req).await }
        })
        .await?;

    let entry = workspace_id.map(|workspace_id| TerminalWorkspaceEntry {
        workspace_id,
        title,
    });
    if let Some(entry) = entry.clone()
        && let Err(error) = persist_mapping(store, handle.clone(), entry).await
    {
        if let Err(close_error) = ptyd
            .call(|client| {
                let handle = handle.clone();
                async move { client.close(&handle, CLOSE_GRACE).await }
            })
            .await
        {
            eprintln!("terminal {handle}: cleanup after failed registration: {close_error}");
        }
        return Err(error);
    }

    let view = TerminalView::from_info(info, entry.as_ref());
    serde_json::to_value(view).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize terminal: {e}"),
        )
    })
}

async fn persist_mapping(
    store: Arc<Mutex<Store>>,
    handle: String,
    entry: TerminalWorkspaceEntry,
) -> Result<(), RpcError> {
    run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let mut mapping = load_mapping(&guard)?;
        mapping.insert(handle, entry);
        save_mapping(&guard, &mapping)
    })
    .await
}

async fn list(
    store: Arc<Mutex<Store>>,
    ptyd: PtydHandle,
    params: Value,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let workspace_sel = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;

    let filter_ws_id = if let Some(sel) = workspace_sel {
        let store_resolve = Arc::clone(&store);
        let ws = run_blocking(move || {
            let guard = store_resolve
                .lock()
                .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
            resolve_workspace(&guard, Some(&sel), cwd.as_deref())
        })
        .await?;
        Some(ws.id)
    } else {
        None
    };

    let terminals = ptyd
        .call(|client| async move { client.list().await })
        .await?;

    let mapping = run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        load_mapping(&guard)
    })
    .await?;

    let views: Vec<TerminalView> = terminals
        .into_iter()
        .filter_map(|info| {
            let entry = mapping.get(&info.handle);
            if let Some(ref target) = filter_ws_id
                && entry.map(|e| &e.workspace_id) != Some(target)
            {
                return None;
            }
            Some(TerminalView::from_info(info, entry))
        })
        .collect();

    serde_json::to_value(views).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize terminals: {e}"),
        )
    })
}

async fn send(ptyd: PtydHandle, params: Value, local: bool) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let handle = require_str(&map, "terminal")?.to_string();
    if local && let Some(bytes) = map.get("bytes") {
        let bytes = serde_json::from_value::<Vec<u8>>(bytes.clone())
            .map_err(|_| invalid_params("'bytes' must be an array of bytes"))?;
        let h = handle.clone();
        let bytes_written = ptyd
            .call(move |client| {
                let (h, bytes) = (h.clone(), bytes.clone());
                async move { client.write(&h, &bytes).await }
            })
            .await?;
        return Ok(json!({ "handle": handle, "bytesWritten": bytes_written }));
    }
    let text = opt_str(&map, "text")?.map(str::to_string);
    let enter = opt_bool(&map, "enter")?.unwrap_or(false);
    let interrupt = opt_bool(&map, "interrupt")?.unwrap_or(false);

    if !interrupt && text.is_none() && !enter {
        return Err(invalid_params(
            "specify at least one of 'text', 'enter', or 'interrupt'",
        ));
    }

    let mut bytes_written = 0usize;
    if interrupt {
        let h = handle.clone();
        bytes_written += ptyd
            .call(move |client| {
                let h = h.clone();
                async move { client.write(&h, b"\x03").await }
            })
            .await?;
    }
    if text.is_some() || enter {
        let h = handle.clone();
        let t = text.clone();
        bytes_written += ptyd
            .call(move |client| {
                let h = h.clone();
                let t = t.clone();
                async move { client.send(&h, t.as_deref(), enter).await }
            })
            .await?;
    }

    Ok(json!({
        "handle": handle,
        "bytesWritten": bytes_written,
    }))
}

async fn read(ptyd: PtydHandle, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let handle = require_str(&map, "terminal")?.to_string();
    let cursor = opt_u64(&map, "cursor")?;
    let lines = opt_usize(&map, "lines")?;

    let h = handle.clone();
    let out = ptyd
        .call(move |client| {
            let h = h.clone();
            async move { client.read(&h, cursor).await }
        })
        .await?;

    let mut text = String::from_utf8_lossy(&out.data).into_owned();
    if let Some(n) = lines {
        text = tail_lines(&text, n);
    }

    Ok(json!({
        "handle": handle,
        "text": text,
        "nextCursor": out.next_cursor,
        "truncated": out.truncated,
    }))
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    if max_lines == 0 {
        return String::new();
    }
    let has_trailing_newline = text.ends_with('\n');
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    if trimmed.is_empty() {
        return text.to_string();
    }
    let lines: Vec<&str> = trimmed.split('\n').collect();
    if lines.len() <= max_lines {
        return text.to_string();
    }
    let mut out = lines[lines.len() - max_lines..].join("\n");
    if has_trailing_newline {
        out.push('\n');
    }
    out
}

async fn resize(ptyd: PtydHandle, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let handle = require_str(&map, "terminal")?.to_string();
    let cols = require_u16(&map, "cols")?;
    let rows = require_u16(&map, "rows")?;

    let h = handle.clone();
    ptyd.call(move |client| {
        let h = h.clone();
        async move { client.resize(&h, cols, rows).await }
    })
    .await?;

    Ok(json!({
        "handle": handle,
        "cols": cols,
        "rows": rows,
    }))
}

async fn close(
    store: Arc<Mutex<Store>>,
    ptyd: PtydHandle,
    params: Value,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let handle = require_str(&map, "terminal")?.to_string();

    let h = handle.clone();
    ptyd.call(move |client| {
        let h = h.clone();
        async move { client.close(&h, CLOSE_GRACE).await }
    })
    .await?;

    let handle_key = handle.clone();
    run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let mut mapping = load_mapping(&guard)?;
        mapping.remove(&handle_key);
        save_mapping(&guard, &mapping)
    })
    .await?;

    Ok(json!({
        "handle": handle,
        "closed": true,
    }))
}

async fn wait(ptyd: PtydHandle, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let handle = require_str(&map, "terminal")?.to_string();
    let for_text = opt_str(&map, "for-text")?
        .or(opt_str(&map, "forText")?)
        .map(str::to_string);
    let for_exit = opt_bool(&map, "for-exit")?
        .or(opt_bool(&map, "forExit")?)
        .unwrap_or(false);
    let timeout_ms = opt_u64(&map, "timeout-ms")?
        .or(opt_u64(&map, "timeoutMs")?)
        .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS);

    if for_text.is_none() && !for_exit {
        return Err(invalid_params("specify 'forText' or 'forExit'"));
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let mut text_matched = for_text.is_none();
        let mut matched_text = None;
        if let Some(ref needle) = for_text {
            let h = handle.clone();
            let out = ptyd
                .call(move |client| {
                    let h = h.clone();
                    async move { client.read(&h, None).await }
                })
                .await?;
            let text = String::from_utf8_lossy(&out.data).into_owned();
            if text.contains(needle) {
                text_matched = true;
                matched_text = Some(text);
            }
        }

        if for_exit {
            let terminals = ptyd
                .call(|client| async move { client.list().await })
                .await?;
            let info = terminals
                .into_iter()
                .find(|t| t.handle == handle)
                .ok_or_else(|| {
                    RpcError::new(
                        ErrorCode::NotFound,
                        format!("terminal '{handle}' not found"),
                    )
                })?;
            if let TerminalState::Exited { code } = info.state
                && text_matched
            {
                return Ok(json!({
                    "handle": handle,
                    "exited": true,
                    "exitCode": code,
                }));
            }
        } else if text_matched {
            return Ok(json!({
                "handle": handle,
                "matched": true,
                "text": matched_text.unwrap_or_default(),
            }));
        }

        if Instant::now() >= deadline {
            return Err(RpcError::new(
                ErrorCode::Timeout,
                format!("timed out waiting on terminal '{handle}' after {timeout_ms} ms"),
            ));
        }

        tokio::time::sleep(WAIT_POLL_INTERVAL).await;
    }
}
