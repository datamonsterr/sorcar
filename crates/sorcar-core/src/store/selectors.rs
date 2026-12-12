//! Project and workspace selector parsing and resolution against [`Store`].

use std::path::{Component, Path};

use crate::paths::{lexical_normalize, normalize_path};
use crate::types::{Project, Workspace, WorkspaceSelector};
use crate::{CoreError, ErrorCode, error::Result};

use super::Store;

/// Returns suggested prefixed selectors for a failed workspace selector lookup (WS-010).
///
/// - Bare non-empty selector `"foo"` -> `["name:foo", "branch:foo"]`
/// - Bare absolute path `"/x/y"` -> `["path:/x/y"]`
/// - Empty, `"active"`, `"current"`, or already-prefixed (`id:`, `path:`, `branch:`, `name:`) -> `[]`
pub fn selector_suggestions(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let is_prefixed_or_keyword = trimmed == "active"
        || trimmed == "current"
        || trimmed.starts_with("id:")
        || trimmed.starts_with("path:")
        || trimmed.starts_with("branch:")
        || trimmed.starts_with("name:");

    if is_prefixed_or_keyword || trimmed.is_empty() {
        return Vec::new();
    }

    if Path::new(trimmed).is_absolute() {
        return vec![format!("path:{trimmed}")];
    }

    vec![format!("name:{trimmed}"), format!("branch:{trimmed}")]
}

/// Resolves a project selector by exact id, absolute root path, or exact name (WS-010).
pub(super) fn resolve_project(store: &Store, raw: &str) -> Result<Project> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "project selector must not be empty",
        ));
    }

    let projects = store.list_projects()?;

    // 1. Exact project id match.
    if let Some(found) = projects.iter().find(|p| p.id.as_str() == trimmed) {
        return Ok(found.clone());
    }

    // 2. Absolute root path match.
    let raw_path = Path::new(trimmed);
    if raw_path.is_absolute() {
        let norm_target = normalize_path(raw_path);
        let lex_target = lexical_normalize(raw_path);
        let matches: Vec<Project> = projects
            .iter()
            .filter(|p| {
                let norm_root = normalize_path(&p.root);
                let lex_root = lexical_normalize(&p.root);
                paths_equal(&norm_root, &norm_target) || paths_equal(&lex_root, &lex_target)
            })
            .cloned()
            .collect();
        if let Some(project) = exactly_one_project(matches, trimmed)? {
            return Ok(project);
        }
    }

    // 3. Exact project name match.
    let matches: Vec<Project> = projects.into_iter().filter(|p| p.name == trimmed).collect();
    if let Some(project) = exactly_one_project(matches, trimmed)? {
        return Ok(project);
    }

    Err(CoreError::new(
        ErrorCode::NotFound,
        format!("no project matched selector '{trimmed}'"),
    ))
}

fn exactly_one_project(mut matches: Vec<Project>, label: &str) -> Result<Option<Project>> {
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches.remove(0))),
        n => Err(CoreError::new(
            ErrorCode::Ambiguous,
            format!("project selector '{label}' matched {n} projects"),
        )),
    }
}

/// Parses and resolves `raw_selector` against `store`, using `cwd` for `"current"`.
pub(super) fn resolve(store: &Store, raw_selector: &str, cwd: Option<&Path>) -> Result<Workspace> {
    let parsed = WorkspaceSelector::parse(raw_selector)?;
    resolve_parsed(store, &parsed, cwd)
}

/// Resolves a parsed [`WorkspaceSelector`] against `store`, using `cwd` for [`WorkspaceSelector::Current`].
pub(super) fn resolve_parsed(
    store: &Store,
    selector: &WorkspaceSelector,
    cwd: Option<&Path>,
) -> Result<Workspace> {
    match selector {
        WorkspaceSelector::Active => store
            .get_active_workspace()?
            .ok_or_else(|| CoreError::new(ErrorCode::NotFound, "no active workspace is set")),
        WorkspaceSelector::Current => {
            let cwd = cwd.ok_or_else(|| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    "current working directory is required to resolve 'current'",
                )
            })?;
            resolve_current(store, cwd)
        }
        WorkspaceSelector::Id(id) => store.get_workspace(id)?.ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("no workspace found with id '{}'", id.as_str()),
            )
        }),
        WorkspaceSelector::Path(target) => resolve_by_path(store, target),
        WorkspaceSelector::Branch(branch) => {
            let matches: Vec<Workspace> = store
                .list_workspaces(None)?
                .into_iter()
                .filter(|ws| ws.branch.as_deref() == Some(branch.as_str()))
                .collect();
            exactly_one(matches, &format!("branch:{branch}"))
        }
        WorkspaceSelector::Name(name) => {
            let matches: Vec<Workspace> = store
                .list_workspaces(None)?
                .into_iter()
                .filter(|ws| ws.name == *name)
                .collect();
            exactly_one(matches, &format!("name:{name}"))
        }
        WorkspaceSelector::Bare(name_or_id) => {
            let matches: Vec<Workspace> = store
                .list_workspaces(None)?
                .into_iter()
                .filter(|ws| ws.id.as_str() == name_or_id || ws.name == *name_or_id)
                .collect();
            exactly_one(matches, name_or_id)
        }
    }
}

fn resolve_current(store: &Store, cwd: &Path) -> Result<Workspace> {
    let norm_cwd = normalize_path(cwd);
    let lex_cwd = lexical_normalize(cwd);

    let mut enclosing: Vec<(usize, Workspace)> = Vec::new();
    for ws in store.list_workspaces(None)? {
        let norm_ws = normalize_path(&ws.path);
        let lex_ws = lexical_normalize(&ws.path);

        if path_contains(&norm_ws, &norm_cwd) {
            enclosing.push((norm_ws.components().count(), ws));
        } else if path_contains(&lex_ws, &lex_cwd) {
            enclosing.push((lex_ws.components().count(), ws));
        }
    }

    let Some(max_depth) = enclosing.iter().map(|(depth, _)| *depth).max() else {
        return Err(CoreError::new(
            ErrorCode::NotFound,
            format!("no workspace contains '{}'", cwd.display()),
        ));
    };

    let deepest: Vec<Workspace> = enclosing
        .into_iter()
        .filter(|(depth, _)| *depth == max_depth)
        .map(|(_, ws)| ws)
        .collect();

    exactly_one(deepest, "current")
}

fn resolve_by_path(store: &Store, target: &Path) -> Result<Workspace> {
    let norm_target = normalize_path(target);
    let lex_target = lexical_normalize(target);

    let matches: Vec<Workspace> = store
        .list_workspaces(None)?
        .into_iter()
        .filter(|ws| {
            let norm_ws = normalize_path(&ws.path);
            let lex_ws = lexical_normalize(&ws.path);
            paths_equal(&norm_ws, &norm_target) || paths_equal(&lex_ws, &lex_target)
        })
        .collect();

    exactly_one(matches, &format!("path:{}", target.display()))
}

fn exactly_one(mut matches: Vec<Workspace>, label: &str) -> Result<Workspace> {
    match matches.len() {
        0 => Err(CoreError::new(
            ErrorCode::NotFound,
            format!("no workspace matched selector '{label}'"),
        )),
        1 => Ok(matches.remove(0)),
        n => Err(CoreError::new(
            ErrorCode::Ambiguous,
            format!("selector '{label}' matched {n} workspaces"),
        )),
    }
}

fn path_contains(container: &Path, candidate: &Path) -> bool {
    if cfg!(windows) {
        let mut container_comps = container.components();
        let mut candidate_comps = candidate.components();
        loop {
            match (container_comps.next(), candidate_comps.next()) {
                (None, _) => return true,
                (Some(_), None) => return false,
                (Some(a), Some(b)) => {
                    if !component_eq_windows(a, b) {
                        return false;
                    }
                }
            }
        }
    } else {
        candidate.starts_with(container)
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        let mut ac = a.components();
        let mut bc = b.components();
        loop {
            match (ac.next(), bc.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) => {
                    if !component_eq_windows(x, y) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
    } else {
        a == b
    }
}

fn component_eq_windows(a: Component<'_>, b: Component<'_>) -> bool {
    a.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
}
