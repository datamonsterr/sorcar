//! Workspace selector parsing and resolution against [`Store`].

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::types::{Workspace, WorkspaceSelector};
use crate::{CoreError, ErrorCode, error::Result};

use super::Store;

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
    let norm_cwd = normalize_for_comparison(cwd);
    let lex_cwd = lexical_normalize(cwd);

    let mut enclosing: Vec<(usize, Workspace)> = Vec::new();
    for ws in store.list_workspaces(None)? {
        let norm_ws = normalize_for_comparison(&ws.path);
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
    let norm_target = normalize_for_comparison(target);
    let lex_target = lexical_normalize(target);

    let matches: Vec<Workspace> = store
        .list_workspaces(None)?
        .into_iter()
        .filter(|ws| {
            let norm_ws = normalize_for_comparison(&ws.path);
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

/// Normalizes a path by canonicalizing its deepest existing ancestor (stripping `\\?\` on Windows)
/// and lexically resolving any non-existent trailing segments.
pub(crate) fn normalize_for_comparison(path: &Path) -> PathBuf {
    let mut existing = Some(path);
    let mut tail: Vec<Component<'_>> = Vec::new();

    while let Some(cur) = existing {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut base = strip_verbatim_prefix(canon);
            for comp in tail.into_iter().rev() {
                if let Component::Normal(part) = comp {
                    base.push(part);
                }
            }
            return lexical_normalize(&base);
        }
        match (cur.parent(), cur.components().next_back()) {
            (Some(parent), Some(comp @ Component::Normal(_))) => {
                tail.push(comp);
                existing = Some(parent);
            }
            (Some(parent), Some(Component::CurDir)) => {
                existing = Some(parent);
            }
            _ => break,
        }
    }

    lexical_normalize(path)
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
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
