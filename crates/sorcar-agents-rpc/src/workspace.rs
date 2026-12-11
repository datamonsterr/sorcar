//! Workspace selectors: how a `workspace` parameter becomes a directory.

use std::path::{Path, PathBuf};

/// Turns the `workspace` parameter of a chat call into a directory.
///
/// The runtime can inject an implementation that understands selectors such as `active`;
/// [`PathOnly`] is the default and accepts existing directories only.
pub trait WorkspaceResolver: Send + Sync + 'static {
    /// The directory `selector` names, or the reason it cannot be resolved.
    fn resolve(&self, selector: &str) -> Result<PathBuf, String>;
}

/// The default resolver: `selector` must be an existing directory path.
#[derive(Debug, Clone, Copy, Default)]
pub struct PathOnly;

impl WorkspaceResolver for PathOnly {
    fn resolve(&self, selector: &str) -> Result<PathBuf, String> {
        let path = Path::new(selector);
        if !selector.trim().is_empty() && path.is_dir() {
            Ok(path.to_path_buf())
        } else {
            Err(format!(
                "a workspace path is required for now: `{selector}` is not an existing directory"
            ))
        }
    }
}
