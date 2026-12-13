//! RPC handlers for `git.*` methods.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use sorcar_core::store::Store;
use sorcar_git::Git;
use sorcar_git::branch::read_branch_status;
use sorcar_git::commit::commit;
use sorcar_git::diff::{DiffKind, DiffScope, read_diff_content, unified_diff};
use sorcar_git::stage::{discard, stage, unstage};
use sorcar_git::status::{StatusArea, read_status};
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, Registry};

use crate::errors::{
    core_to_rpc, git_to_rpc, invalid_params, opt_bool, opt_cwd, opt_str, params_object, require_str,
};
use crate::run_blocking;
use crate::selector::resolve_workspace;

const STATUS_LIMIT: usize = 10_000;

/// Registers `git.status`, `git.stage`, `git.unstage`, `git.discard`, `git.commit`,
/// `git.branch`, and `git.diff` on `registry`.
pub(crate) fn register(registry: &mut Registry, store: &Arc<Mutex<Store>>) -> Result<(), RpcError> {
    let s = Arc::clone(store);
    registry.register("git.status", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { status_cmd(store, params).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.stage", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { stage_cmd(store, params, ctx.is_local()).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.unstage", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { unstage_cmd(store, params, ctx.is_local()).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.discard", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { discard_cmd(store, params, ctx.is_local()).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.commit", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { commit_cmd(store, params, ctx.is_local()).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.branch", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { branch_cmd(store, params).await }
    })?;

    let s = Arc::clone(store);
    registry.register("git.diff", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { diff_cmd(store, params).await }
    })?;

    Ok(())
}

fn resolve_workspace_git(
    store: &Arc<Mutex<Store>>,
    selector: Option<&str>,
    cwd: Option<&std::path::Path>,
) -> Result<Git, RpcError> {
    let guard = store
        .lock()
        .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
    let ws = resolve_workspace(&guard, selector, cwd)?;
    if !ws.path.exists() {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("workspace path does not exist: {}", ws.path.display()),
        ));
    }
    Ok(Git::new(ws.path))
}

struct MutationTarget {
    selector: Option<String>,
    cwd: Option<PathBuf>,
    directory: Option<PathBuf>,
}

impl MutationTarget {
    fn from_params(map: &Map<String, Value>, local: bool) -> Result<Self, RpcError> {
        // SO-owned worktrees are visible in the desktop before they exist in the profile store.
        let directory = if local {
            opt_str(map, "directory")?.map(PathBuf::from)
        } else {
            None
        };
        if directory.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err(invalid_params("'directory' must be an absolute path"));
        }
        Ok(Self {
            directory,
            selector: opt_str(map, "workspace")?.map(str::to_string),
            cwd: opt_cwd(map)?,
        })
    }

    fn resolve(self, store: &Arc<Mutex<Store>>) -> Result<Git, RpcError> {
        if let Some(directory) = self.directory {
            Ok(Git::new(directory))
        } else {
            resolve_workspace_git(store, self.selector.as_deref(), self.cwd.as_deref())
        }
    }
}

fn extract_paths(map: &Map<String, Value>) -> Result<Vec<String>, RpcError> {
    if let Some(val) = map.get("paths")
        && !val.is_null()
    {
        let arr = val
            .as_array()
            .ok_or_else(|| invalid_params("'paths' must be an array of strings"))?;
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| invalid_params("every element in 'paths' must be a string"))?;
            out.push(s.to_string());
        }
        if out.is_empty() {
            return Err(invalid_params("'paths' must not be empty"));
        }
        return Ok(out);
    }

    if let Some(path) = opt_str(map, "path")? {
        return Ok(vec![path.to_string()]);
    }

    Err(invalid_params(
        "missing required parameter 'paths' or 'path'",
    ))
}

async fn status_cmd(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;

    run_blocking(move || {
        let git = resolve_workspace_git(&store, selector.as_deref(), cwd.as_deref())?;
        let status = read_status(&git, STATUS_LIMIT).map_err(git_to_rpc)?;
        let branch = read_branch_status(&git).map_err(git_to_rpc)?;
        Ok(json!({
            "branch": branch,
            "entries": status.entries,
            "statusLength": status.status_length,
            "didHitLimit": status.did_hit_limit,
        }))
    })
    .await
}

async fn stage_cmd(
    store: Arc<Mutex<Store>>,
    params: Value,
    local: bool,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let target = MutationTarget::from_params(&map, local)?;
    let paths = extract_paths(&map)?;

    run_blocking(move || {
        let git = target.resolve(&store)?;
        let path_refs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        stage(&git, &path_refs).map_err(core_to_rpc)?;
        Ok(json!({ "staged": paths }))
    })
    .await
}

async fn unstage_cmd(
    store: Arc<Mutex<Store>>,
    params: Value,
    local: bool,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let target = MutationTarget::from_params(&map, local)?;
    let paths = extract_paths(&map)?;

    run_blocking(move || {
        let git = target.resolve(&store)?;
        let path_refs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        unstage(&git, &path_refs).map_err(core_to_rpc)?;
        Ok(json!({ "unstaged": paths }))
    })
    .await
}

async fn discard_cmd(
    store: Arc<Mutex<Store>>,
    params: Value,
    local: bool,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let target = MutationTarget::from_params(&map, local)?;
    let path = require_str(&map, "path")?.to_string();

    run_blocking(move || {
        let git = target.resolve(&store)?;
        discard(&git, &path).map_err(core_to_rpc)?;
        Ok(json!({ "discarded": path }))
    })
    .await
}

async fn commit_cmd(
    store: Arc<Mutex<Store>>,
    params: Value,
    local: bool,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let target = MutationTarget::from_params(&map, local)?;
    let message = require_str(&map, "message")?.to_string();

    run_blocking(move || {
        let git = target.resolve(&store)?;
        let res = commit(&git, &message).map_err(core_to_rpc)?;
        serde_json::to_value(res).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize commit result: {e}"),
            )
        })
    })
    .await
}

async fn branch_cmd(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;

    run_blocking(move || {
        let git = resolve_workspace_git(&store, selector.as_deref(), cwd.as_deref())?;
        let branch = read_branch_status(&git).map_err(git_to_rpc)?;
        serde_json::to_value(branch).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize branch status: {e}"),
            )
        })
    })
    .await
}

async fn diff_cmd(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;
    let path = opt_str(&map, "path")?.map(str::to_string);
    let staged = opt_bool(&map, "staged")?.unwrap_or(false);

    run_blocking(move || {
        let git = resolve_workspace_git(&store, selector.as_deref(), cwd.as_deref())?;
        let scope = if staged {
            DiffScope::Staged
        } else {
            DiffScope::Unstaged
        };

        if let Some(p) = path {
            let content = read_diff_content(&git, &p, scope).map_err(core_to_rpc)?;
            let diff = unified_diff(&p, &content);
            return Ok(json!({
                "path": p,
                "kind": content.kind,
                "diff": diff,
            }));
        }

        let status = read_status(&git, STATUS_LIMIT).map_err(git_to_rpc)?;
        let mut combined = String::new();
        let mut any_binary = false;

        for entry in &status.entries {
            let matches_scope = match scope {
                DiffScope::Staged => entry.area == StatusArea::Staged,
                DiffScope::Unstaged => {
                    entry.area == StatusArea::Unstaged || entry.area == StatusArea::Untracked
                }
            };
            if !matches_scope {
                continue;
            }
            let content = read_diff_content(&git, &entry.path, scope).map_err(core_to_rpc)?;
            if content.kind == DiffKind::Binary {
                any_binary = true;
            }
            let chunk = unified_diff(&entry.path, &content);
            combined.push_str(&chunk);
            if !combined.ends_with('\n') && !chunk.is_empty() {
                combined.push('\n');
            }
        }

        let kind = if any_binary {
            DiffKind::Binary
        } else {
            DiffKind::Text
        };
        Ok(json!({
            "path": Value::Null,
            "kind": kind,
            "diff": combined,
        }))
    })
    .await
}
