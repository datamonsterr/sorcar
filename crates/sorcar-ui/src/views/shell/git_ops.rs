//! Git mutations through the embedded runtime, with direct reads for rendering.

use std::path::PathBuf;

use serde_json::{Value, json};
use sorcar_core::{CoreError, ErrorCode, Workspace, error::Result};
use sorcar_git::{commit::CommitResult, diff::DiffContent, status::GitStatus};

use crate::model::bridge::SharedBridge;
use crate::model::source_control::{CliGitOps, GitOps};

pub(super) struct RuntimeGitOps {
    reads: CliGitOps,
    bridge: Option<SharedBridge>,
    selector: String,
    directory: Option<PathBuf>,
}

impl RuntimeGitOps {
    pub(super) fn new(workspace: &Workspace, bridge: Option<SharedBridge>) -> Self {
        Self {
            reads: CliGitOps::for_path(&workspace.path),
            bridge,
            selector: format!("id:{}", workspace.id),
            directory: workspace.is_so_owned().then(|| workspace.path.clone()),
        }
    }

    fn call(&self, method: &str, mut params: Value) -> Result<Value> {
        let bridge = self
            .bridge
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::Io, "Source-control runtime unavailable"))?;
        params["workspace"] = json!(self.selector);
        if let Some(directory) = &self.directory {
            params["directory"] = json!(directory);
        }
        bridge
            .call(method, params)
            .map_err(|error| CoreError::new(ErrorCode::Git, error.to_string()))
    }
}

impl GitOps for RuntimeGitOps {
    fn stage(&self, paths: &[String]) -> Result<()> {
        self.call("git.stage", json!({ "paths": paths })).map(drop)
    }

    fn unstage(&self, paths: &[String]) -> Result<()> {
        self.call("git.unstage", json!({ "paths": paths }))
            .map(drop)
    }

    fn discard(&self, path: &str) -> Result<()> {
        self.call("git.discard", json!({ "path": path })).map(drop)
    }

    fn commit(&self, message: &str) -> Result<CommitResult> {
        let value = self.call("git.commit", json!({ "message": message }))?;
        serde_json::from_value(value).map_err(|error| {
            CoreError::new(ErrorCode::Git, format!("Invalid commit response: {error}"))
        })
    }

    fn status(&self) -> Result<GitStatus> {
        self.reads.status()
    }

    fn file_diff(&self, path: &str, staged: bool) -> Result<DiffContent> {
        self.reads.file_diff(path, staged)
    }
}
