//! RPC handlers for `workspace.*` methods.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{Value, json};
use sorcar_core::naming::sanitize_worktree_name;
use sorcar_core::paths::normalize_path;
use sorcar_core::store::Store;
use sorcar_core::{ProjectId, ProjectKind, Workspace, WorkspaceId};
use sorcar_git::projects::sync_workspaces;
use sorcar_git::worktree::{CreateOptions, RemoveOptions, create, remove};
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, Registry};

use crate::errors::{
    core_to_rpc, invalid_params, opt_bool, opt_cwd, opt_str, params_object, require_str,
};
use crate::run_blocking;
use crate::selector::resolve_workspace;

/// Wire representation of a workspace returned by `workspace.*` RPC methods.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceView {
    id: WorkspaceId,
    name: String,
    branch: Option<String>,
    path: PathBuf,
    project: ProjectId,
    is_main: bool,
    missing: bool,
    unread: bool,
    active: bool,
}

impl WorkspaceView {
    fn from_workspace(ws: Workspace, active_id: Option<&WorkspaceId>) -> Self {
        let active = active_id == Some(&ws.id);
        Self {
            id: ws.id,
            name: ws.name,
            branch: ws.branch,
            path: ws.path,
            project: ws.project_id,
            is_main: ws.is_main,
            missing: ws.missing,
            unread: ws.unread,
            active,
        }
    }
}

/// Registers `workspace.list`, `workspace.create`, `workspace.show`, `workspace.switch`,
/// `workspace.rename`, and `workspace.rm` on `registry`.
pub(crate) fn register(
    registry: &mut Registry,
    store: &Arc<Mutex<Store>>,
    data_dir: &Path,
) -> Result<(), RpcError> {
    let s = Arc::clone(store);
    registry.register("workspace.list", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { list(store, params).await }
    })?;

    let s = Arc::clone(store);
    let d = data_dir.to_path_buf();
    registry.register(
        "workspace.create",
        move |ctx: CallContext, params: Value| {
            let store = Arc::clone(&s);
            let data_dir = d.clone();
            async move { create_ws(ctx, store, data_dir, params).await }
        },
    )?;

    let s = Arc::clone(store);
    registry.register("workspace.show", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { show(store, params).await }
    })?;

    let s = Arc::clone(store);
    registry.register(
        "workspace.switch",
        move |ctx: CallContext, params: Value| {
            let store = Arc::clone(&s);
            async move { switch(ctx, store, params).await }
        },
    )?;

    let s = Arc::clone(store);
    registry.register(
        "workspace.rename",
        move |ctx: CallContext, params: Value| {
            let store = Arc::clone(&s);
            async move { rename(ctx, store, params).await }
        },
    )?;

    let s = Arc::clone(store);
    registry.register("workspace.rm", move |ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { rm(ctx, store, params).await }
    })?;

    Ok(())
}

async fn list(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let project_selector = opt_str(&map, "project")?.map(str::to_string);

    run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;

        let workspaces = match project_selector {
            Some(sel) => {
                let project = guard.resolve_project(&sel).map_err(core_to_rpc)?;
                let _ = sync_workspaces(&guard, &project);
                guard
                    .list_workspaces(Some(&project.id))
                    .map_err(core_to_rpc)?
            }
            None => {
                let projects = guard.list_projects().map_err(core_to_rpc)?;
                for project in &projects {
                    let _ = sync_workspaces(&guard, project);
                }
                guard.list_workspaces(None).map_err(core_to_rpc)?
            }
        };

        let active_id = guard.get_active_workspace_id().map_err(core_to_rpc)?;
        let views: Vec<WorkspaceView> = workspaces
            .into_iter()
            .map(|ws| WorkspaceView::from_workspace(ws, active_id.as_ref()))
            .collect();

        serde_json::to_value(views).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize workspaces: {e}"),
            )
        })
    })
    .await
}

async fn create_ws(
    ctx: CallContext,
    store: Arc<Mutex<Store>>,
    data_dir: PathBuf,
    params: Value,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let project_sel = require_str(&map, "project")?.to_string();
    let name = require_str(&map, "name")?.to_string();
    if name.trim().is_empty() {
        return Err(invalid_params("'name' must not be empty"));
    }
    let branch = opt_str(&map, "branch")?.map(str::to_string);
    let base = opt_str(&map, "base")?.map(str::to_string);
    let adjacent = ctx.is_local() && opt_bool(&map, "adjacent")?.unwrap_or(false);

    let view = run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let project = guard.resolve_project(&project_sel).map_err(core_to_rpc)?;
        if project.kind != ProjectKind::Repo {
            return Err(RpcError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "cannot create worktree workspace in folder project '{}'",
                    project.name
                ),
            ));
        }

        let worktrees_dir = if adjacent {
            PathBuf::from("../sorcar-worktrees")
        } else {
            let sanitized_proj = sanitize_worktree_name(&project.name).map_err(core_to_rpc)?;
            data_dir.join("worktrees").join(sanitized_proj)
        };

        let created = create(
            &project.root,
            CreateOptions {
                name,
                branch,
                base,
                default_base: project.default_base.clone(),
                branch_prefix: None,
                worktrees_dir,
            },
        )
        .map_err(core_to_rpc)?;

        let created_norm = normalize_path(&created.path);
        let synced = sync_workspaces(&guard, &project).map_err(core_to_rpc)?;
        let ws = synced
            .into_iter()
            .find(|w| normalize_path(&w.path) == created_norm)
            .ok_or_else(|| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!(
                        "created worktree at '{}' was not found after sync",
                        created.path.display()
                    ),
                )
            })?;

        let active_id = guard.get_active_workspace_id().map_err(core_to_rpc)?;
        Ok(WorkspaceView::from_workspace(ws, active_id.as_ref()))
    })
    .await?;

    ctx.events().publish(
        "workspace.changed",
        json!({ "id": view.id, "change": "created" }),
    );

    serde_json::to_value(view).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize workspace: {e}"),
        )
    })
}

async fn show(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;

    run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let ws = resolve_workspace(&guard, selector.as_deref(), cwd.as_deref())?;
        let active_id = guard.get_active_workspace_id().map_err(core_to_rpc)?;
        let view = WorkspaceView::from_workspace(ws, active_id.as_ref());
        serde_json::to_value(view).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to serialize workspace: {e}"),
            )
        })
    })
    .await
}

async fn switch(
    ctx: CallContext,
    store: Arc<Mutex<Store>>,
    params: Value,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;
    let mark_read = ctx.is_local();

    let view = run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let mut ws = resolve_workspace(&guard, selector.as_deref(), cwd.as_deref())?;
        guard
            .set_active_workspace(Some(&ws.id))
            .map_err(core_to_rpc)?;
        if mark_read && ws.unread {
            guard.set_unread(&ws.id, false).map_err(core_to_rpc)?;
            ws.unread = false;
        }
        let id = ws.id.clone();
        Ok(WorkspaceView::from_workspace(ws, Some(&id)))
    })
    .await?;

    ctx.events().publish(
        "workspace.changed",
        json!({ "id": view.id, "change": "switched" }),
    );

    serde_json::to_value(view).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize workspace: {e}"),
        )
    })
}

async fn rename(
    ctx: CallContext,
    store: Arc<Mutex<Store>>,
    params: Value,
) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let new_name = require_str(&map, "name")?.to_string();
    let cwd = opt_cwd(&map)?;

    let view = run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let ws = resolve_workspace(&guard, selector.as_deref(), cwd.as_deref())?;
        let updated = guard
            .rename_workspace(&ws.id, &new_name)
            .map_err(core_to_rpc)?;
        let active_id = guard.get_active_workspace_id().map_err(core_to_rpc)?;
        Ok(WorkspaceView::from_workspace(updated, active_id.as_ref()))
    })
    .await?;

    ctx.events().publish(
        "workspace.changed",
        json!({ "id": view.id, "change": "renamed" }),
    );

    serde_json::to_value(view).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize workspace: {e}"),
        )
    })
}

async fn rm(ctx: CallContext, store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = opt_str(&map, "workspace")?.map(str::to_string);
    let cwd = opt_cwd(&map)?;
    let force = opt_bool(&map, "force")?.unwrap_or(false);
    let delete_branch = opt_bool(&map, "delete-branch")?
        .or(opt_bool(&map, "deleteBranch")?)
        .unwrap_or(false);

    let result = run_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| RpcError::new(ErrorCode::Internal, "store lock poisoned"))?;
        let ws = resolve_workspace(&guard, selector.as_deref(), cwd.as_deref())?;
        let project = guard
            .get_project(&ws.project_id)
            .map_err(core_to_rpc)?
            .ok_or_else(|| {
                RpcError::new(
                    ErrorCode::NotFound,
                    format!("owning project '{}' not found", ws.project_id.as_str()),
                )
            })?;

        if project.kind != ProjectKind::Repo {
            return Err(RpcError::new(
                ErrorCode::Conflict,
                "cannot remove the main workspace of a folder project",
            ));
        }

        let report = remove(
            &project.root,
            &ws.path,
            RemoveOptions {
                force,
                delete_branch,
                base_branch: project.default_base.clone(),
            },
        )
        .map_err(core_to_rpc)?;

        guard.remove_workspace(&ws.id).map_err(core_to_rpc)?;

        Ok((ws.id, report))
    })
    .await?;

    let (ws_id, report) = result;
    ctx.events().publish(
        "workspace.changed",
        json!({ "id": ws_id, "change": "removed" }),
    );

    Ok(json!({
        "id": ws_id,
        "removed": true,
        "report": report,
    }))
}
