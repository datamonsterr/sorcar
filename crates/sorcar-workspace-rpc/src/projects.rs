//! RPC handlers for `project.*` methods.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sorcar_core::ProjectKind;
use sorcar_core::store::Store;
use sorcar_git::projects::register_project;
use sorcar_rpc::proto::RpcError;
use sorcar_rpc::server::{CallContext, Registry};

use crate::errors::{core_to_rpc, invalid_params, opt_str, params_object, require_str};
use crate::run_blocking;
use crate::selector::resolve_project;

/// Registers `project.add`, `project.list`, and `project.remove` on `registry`.
pub(crate) fn register(registry: &mut Registry, store: &Arc<Mutex<Store>>) -> Result<(), RpcError> {
    let s = Arc::clone(store);
    registry.register("project.add", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { add(store, params).await }
    })?;

    let s = Arc::clone(store);
    registry.register("project.list", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { list(store, params).await }
    })?;

    let s = Arc::clone(store);
    registry.register("project.remove", move |_ctx: CallContext, params: Value| {
        let store = Arc::clone(&s);
        async move { remove(store, params).await }
    })?;

    Ok(())
}

async fn add(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let path_str = require_str(&map, "path")?.trim().to_string();
    if path_str.is_empty() {
        return Err(invalid_params("'path' must not be empty"));
    }
    let kind = match opt_str(&map, "kind")? {
        None | Some("repo") => ProjectKind::Repo,
        Some("folder") => ProjectKind::Folder,
        Some(other) => {
            return Err(invalid_params(format!(
                "invalid project kind '{other}'; expected 'repo' or 'folder'"
            )));
        }
    };
    let path = PathBuf::from(path_str);

    run_blocking(move || {
        let guard = store.lock().map_err(|_| {
            RpcError::new(
                sorcar_rpc::proto::ErrorCode::Internal,
                "store lock poisoned",
            )
        })?;
        let registered = register_project(&guard, &path, kind).map_err(core_to_rpc)?;
        serde_json::to_value(registered).map_err(|e| {
            RpcError::new(
                sorcar_rpc::proto::ErrorCode::Internal,
                format!("failed to serialize project: {e}"),
            )
        })
    })
    .await
}

async fn list(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let _map = params_object(&params)?;
    run_blocking(move || {
        let guard = store.lock().map_err(|_| {
            RpcError::new(
                sorcar_rpc::proto::ErrorCode::Internal,
                "store lock poisoned",
            )
        })?;
        let projects = guard.list_projects().map_err(core_to_rpc)?;
        serde_json::to_value(projects).map_err(|e| {
            RpcError::new(
                sorcar_rpc::proto::ErrorCode::Internal,
                format!("failed to serialize projects: {e}"),
            )
        })
    })
    .await
}

async fn remove(store: Arc<Mutex<Store>>, params: Value) -> Result<Value, RpcError> {
    let map = params_object(&params)?;
    let selector = require_str(&map, "project")?.to_string();

    run_blocking(move || {
        let guard = store.lock().map_err(|_| {
            RpcError::new(
                sorcar_rpc::proto::ErrorCode::Internal,
                "store lock poisoned",
            )
        })?;
        let project = resolve_project(&guard, &selector)?;
        let removed = guard.remove_project(&project.id).map_err(core_to_rpc)?;
        Ok(json!({
            "id": project.id,
            "removed": removed,
        }))
    })
    .await
}
