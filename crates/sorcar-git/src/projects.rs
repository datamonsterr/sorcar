//! Registering projects and syncing their workspaces into the store (WS-001, WS-016).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sorcar_core::error::Result;
use sorcar_core::naming::sanitize_display_name;
use sorcar_core::store::Store;
use sorcar_core::{CoreError, ErrorCode, Project, ProjectId, ProjectKind, Workspace, WorkspaceId};

use crate::worktree::default_base_ref;
use crate::worktree_list::{WorktreeEntry, list_worktrees};
use crate::{Git, GitError};

/// Result of registering a project: the persisted project and its initial workspaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredProject {
    /// Registered project record.
    pub project: Project,
    /// Workspaces belonging to the project after registration/sync.
    pub workspaces: Vec<Workspace>,
}

/// Registers a git repository or plain folder as a project in `store` (WS-001).
///
/// - `ProjectKind::Repo`: detects the repository toplevel via `git rev-parse --show-toplevel`,
///   maps `dubious ownership` / `safe.directory` refusals into an error naming the repository and
///   suggesting `git config --global --add safe.directory <path>` without touching `store`, and
///   creates a workspace for each worktree reported by `git worktree list` (marking the main
///   worktree with `is_main = true`).
/// - `ProjectKind::Folder`: registers the directory as a folder project with a single workspace
///   whose id is of the form `folder:<id>`.
pub fn register_project(
    store: &Store,
    path: &Path,
    kind: ProjectKind,
) -> Result<RegisteredProject> {
    let canonical = canonicalize_existing_dir(path)?;
    match kind {
        ProjectKind::Folder => register_folder_project(store, &canonical),
        ProjectKind::Repo => register_repo_project_with(store, &canonical, |dir| {
            let toplevel = Git::new(dir).run_trimmed(["rev-parse", "--show-toplevel"])?;
            let entries = list_worktrees(&Git::new(Path::new(&toplevel)))?;
            Ok((PathBuf::from(toplevel), entries))
        }),
    }
}

/// Refreshes a project's workspaces in `store` from git worktree state / disk presence (WS-016).
///
/// - Updates branch names and refreshes unpinned display names to follow the branch while leaving
///   pinned display names unchanged (WS-011).
/// - Marks workspaces whose checkout folder is missing on disk (or prunable) with `missing = true`
///   rather than silently dropping them (WS-016).
pub fn sync_workspaces(store: &Store, project: &Project) -> Result<Vec<Workspace>> {
    match project.kind {
        ProjectKind::Folder => sync_folder_workspaces(store, project),
        ProjectKind::Repo => {
            let entries = list_worktrees(&Git::new(&project.root))
                .map_err(|err| map_git_error(err, &project.root))?;
            sync_repo_workspaces_with_entries(store, project, &entries)
        }
    }
}

/// Maps a git stderr indicating repository ownership refusal (`dubious ownership` / `safe.directory`)
/// into a [`CoreError`] naming `repo_path` and including `git config --global --add safe.directory <path>`.
///
/// Returns `None` when `stderr` is not an ownership refusal.
pub fn map_dubious_ownership_error(stderr: &str, repo_path: &Path) -> Option<CoreError> {
    let lower = stderr.to_ascii_lowercase();
    if !lower.contains("dubious ownership")
        && !lower.contains("safe.directory")
        && !lower.contains("unsafe repository")
    {
        return None;
    }
    let display = repo_path.display();
    Some(CoreError::new(
        ErrorCode::Git,
        format!(
            "Git detected dubious ownership in repository at {display}. \
             To trust it, run: git config --global --add safe.directory {display}"
        ),
    ))
}

fn register_folder_project(store: &Store, canonical: &Path) -> Result<RegisteredProject> {
    let suffix = stable_id_suffix(canonical);
    let project_id = ProjectId::folder(&suffix);

    if let Some(existing) = store.get_project(&project_id)? {
        if existing.kind != ProjectKind::Folder {
            return Err(CoreError::new(
                ErrorCode::Conflict,
                format!(
                    "path {} is already registered as a repo",
                    canonical.display()
                ),
            ));
        }
        let workspaces = sync_folder_workspaces(store, &existing)?;
        return Ok(RegisteredProject {
            project: existing,
            workspaces,
        });
    }

    let name = folder_display_name(canonical);
    let project = Project {
        id: project_id.clone(),
        name: name.clone(),
        root: canonical.to_path_buf(),
        kind: ProjectKind::Folder,
        default_base: None,
    };
    let workspace = Workspace {
        id: WorkspaceId::folder(&suffix),
        project_id,
        name,
        name_pinned: false,
        branch: None,
        path: canonical.to_path_buf(),
        is_main: true,
        missing: false,
        unread: false,
        so_owner: None,
    };

    store.insert_project(&project)?;
    store.upsert_workspace(&workspace)?;
    Ok(RegisteredProject {
        project,
        workspaces: vec![workspace],
    })
}

fn register_repo_project_with<F>(
    store: &Store,
    canonical: &Path,
    probe: F,
) -> Result<RegisteredProject>
where
    F: FnOnce(&Path) -> std::result::Result<(PathBuf, Vec<WorktreeEntry>), GitError>,
{
    let (toplevel, entries) = probe(canonical).map_err(|err| map_git_error(err, canonical))?;
    let main_entry = entries.iter().find(|e| !e.bare).ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "bare repository at {} has no main worktree",
                toplevel.display()
            ),
        )
    })?;
    let main_root = comparable_dunce(&main_entry.path);
    let project_id = ProjectId::repo(stable_id_suffix(&main_root));

    if let Some(existing) = store.get_project(&project_id)? {
        if existing.kind != ProjectKind::Repo {
            return Err(CoreError::new(
                ErrorCode::Conflict,
                format!(
                    "path {} is already registered as a folder",
                    main_root.display()
                ),
            ));
        }
        let workspaces = sync_repo_workspaces_with_entries(store, &existing, &entries)?;
        return Ok(RegisteredProject {
            project: existing,
            workspaces,
        });
    }

    let default_base = default_base_ref(&Git::new(&main_root)).ok().flatten();
    let project = Project {
        id: project_id,
        name: folder_display_name(&main_root),
        root: main_root,
        kind: ProjectKind::Repo,
        default_base,
    };
    store.insert_project(&project)?;
    let workspaces = sync_repo_workspaces_with_entries(store, &project, &entries)?;
    Ok(RegisteredProject {
        project,
        workspaces,
    })
}

fn sync_folder_workspaces(store: &Store, project: &Project) -> Result<Vec<Workspace>> {
    let mut workspaces = store.list_workspaces(Some(&project.id))?;
    for ws in &mut workspaces {
        let missing = !ws.path.exists();
        if ws.missing != missing {
            ws.missing = missing;
            store.upsert_workspace(ws)?;
        }
    }
    Ok(workspaces)
}

fn sync_repo_workspaces_with_entries(
    store: &Store,
    project: &Project,
    entries: &[WorktreeEntry],
) -> Result<Vec<Workspace>> {
    let existing = store.list_workspaces(Some(&project.id))?;
    let mut matched_ids = HashSet::new();
    let main_idx = entries.iter().position(|e| !e.bare);

    for (idx, entry) in entries.iter().enumerate() {
        if entry.bare {
            continue;
        }
        let entry_path = comparable_dunce(&entry.path);
        let is_main = Some(idx) == main_idx;
        let branch = entry.branch().map(str::to_owned);
        let missing = entry.prunable || !entry_path.exists();

        let prev = existing
            .iter()
            .find(|ws| comparable_dunce(&ws.path) == entry_path);

        let updated = match prev {
            Some(prev) => {
                matched_ids.insert(prev.id.clone());
                let name = if prev.name_pinned {
                    prev.name.clone()
                } else {
                    worktree_display_name(branch.as_deref(), &entry_path)
                };
                Workspace {
                    id: prev.id.clone(),
                    project_id: project.id.clone(),
                    name,
                    name_pinned: prev.name_pinned,
                    branch,
                    path: entry_path,
                    is_main,
                    missing,
                    unread: prev.unread,
                    so_owner: prev.so_owner.clone(),
                }
            }
            None => Workspace {
                id: WorkspaceId(format!(
                    "ws:{}:{}",
                    project.id.as_str(),
                    fnv1a_hex(&entry_path.to_string_lossy())
                )),
                project_id: project.id.clone(),
                name: worktree_display_name(branch.as_deref(), &entry_path),
                name_pinned: false,
                branch,
                path: entry_path,
                is_main,
                missing,
                unread: false,
                so_owner: None,
            },
        };
        store.upsert_workspace(&updated)?;
    }

    for prev in existing {
        if !matched_ids.contains(&prev.id) && !prev.missing {
            let mut marked = prev;
            marked.missing = true;
            store.upsert_workspace(&marked)?;
        }
    }

    store.list_workspaces(Some(&project.id))
}

fn map_git_error(err: GitError, repo_path: &Path) -> CoreError {
    if let GitError::Failed { ref stderr, .. } = err
        && let Some(mapped) = map_dubious_ownership_error(stderr, repo_path)
    {
        return mapped;
    }
    err.into()
}

fn canonicalize_existing_dir(path: &Path) -> Result<PathBuf> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("path does not exist: {}", path.display()),
            ));
        }
        Err(err) => return Err(err.into()),
    };
    if !meta.is_dir() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("path is not a directory: {}", path.display()),
        ));
    }
    Ok(strip_verbatim_prefix(fs::canonicalize(path)?))
}

fn comparable_dunce(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        strip_verbatim_prefix(canon)
    } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        comparable_dunce(parent).join(name)
    } else {
        path.to_path_buf()
    }
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

fn folder_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| sanitize_display_name(&n.to_string_lossy()))
        .unwrap_or_else(|| "project".to_owned())
}

fn worktree_display_name(branch: Option<&str>, path: &Path) -> String {
    branch
        .and_then(sanitize_display_name)
        .or_else(|| {
            path.file_name()
                .and_then(|n| sanitize_display_name(&n.to_string_lossy()))
        })
        .unwrap_or_else(|| "workspace".to_owned())
}

fn stable_id_suffix(path: &Path) -> String {
    let raw_name = folder_display_name(path);
    let slug: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let hash = fnv1a_hex(&path.to_string_lossy());
    if slug.is_empty() {
        hash
    } else {
        format!("{slug}-{hash}")
    }
}

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_repo::{TestRepo, dunce};
    use crate::worktree::{CreateOptions, create};

    #[test]
    fn ws_001_registers_git_repo_with_main_and_linked_worktrees() {
        let repo = TestRepo::with_commit();
        let wt_dir = repo.dir.path().join("worktrees");
        let created = create(
            &repo.path,
            CreateOptions {
                name: "task-a".to_owned(),
                branch: None,
                base: Some("main".to_owned()),
                default_base: None,
                branch_prefix: None,
                worktrees_dir: wt_dir,
            },
        )
        .unwrap();

        let store = Store::open_in_memory().unwrap();
        let registered = register_project(&store, &repo.path, ProjectKind::Repo).unwrap();
        assert!(registered.project.id.as_str().starts_with("repo:"));
        assert_eq!(registered.project.kind, ProjectKind::Repo);
        assert_eq!(dunce(&registered.project.root), repo.path);

        let projects = store.list_projects().unwrap();
        assert_eq!(projects, vec![registered.project.clone()]);

        let workspaces = store.list_workspaces(Some(&registered.project.id)).unwrap();
        assert_eq!(workspaces.len(), 2);
        assert!(workspaces[0].is_main);
        assert_eq!(dunce(&workspaces[0].path), repo.path);
        assert_eq!(workspaces[0].branch.as_deref(), Some("main"));
        assert!(!workspaces[1].is_main);
        assert_eq!(dunce(&workspaces[1].path), dunce(&created.path));
        assert_eq!(workspaces[1].branch.as_deref(), Some("task-a"));
    }

    #[test]
    fn ws_001_registers_non_repo_as_folder_with_folder_id() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dunce(dir.path()).join("plain-folder");
        fs::create_dir_all(&folder).unwrap();

        let store = Store::open_in_memory().unwrap();
        let registered = register_project(&store, &folder, ProjectKind::Folder).unwrap();
        assert!(registered.project.id.as_str().starts_with("folder:"));
        assert_eq!(registered.project.kind, ProjectKind::Folder);
        assert_eq!(registered.workspaces.len(), 1);
        let ws = &registered.workspaces[0];
        assert!(ws.id.as_str().starts_with("folder:"));
        assert!(ws.is_main);
        assert_eq!(ws.branch, None);
        assert_eq!(dunce(&ws.path), folder);
    }

    #[test]
    fn ws_001_dubious_ownership_mapping_and_refusal_registers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let repo_path = dunce(dir.path()).join("untrusted-repo");
        fs::create_dir_all(&repo_path).unwrap();

        let sample_stderr = format!(
            "fatal: detected dubious ownership in repository at '{}'\n\
             To add an exception for this directory, call:\n\n\
             \tgit config --global --add safe.directory {}\n",
            repo_path.display(),
            repo_path.display()
        );
        let mapped = map_dubious_ownership_error(&sample_stderr, &repo_path).unwrap();
        assert_eq!(mapped.code(), ErrorCode::Git);
        let msg = mapped.to_string();
        assert!(msg.contains(&repo_path.display().to_string()), "{msg}");
        assert!(
            msg.contains(&format!(
                "git config --global --add safe.directory {}",
                repo_path.display()
            )),
            "{msg}"
        );

        assert!(map_dubious_ownership_error("fatal: not a git repository", &repo_path).is_none());

        let store = Store::open_in_memory().unwrap();
        let err = register_repo_project_with(&store, &repo_path, |_| {
            Err(GitError::Failed {
                args: "rev-parse --show-toplevel".to_owned(),
                code: Some(128),
                stderr: sample_stderr.clone(),
            })
        })
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::Git);
        assert!(err.to_string().contains("safe.directory"));
        assert!(store.list_projects().unwrap().is_empty());
        assert!(store.list_workspaces(None).unwrap().is_empty());
    }

    #[test]
    fn ws_016_sync_marks_deleted_folder_missing_without_dropping_and_respects_pin() {
        let repo = TestRepo::with_commit();
        let wt_dir = repo.dir.path().join("worktrees");
        let created = create(
            &repo.path,
            CreateOptions {
                name: "ephemeral".to_owned(),
                branch: None,
                base: Some("main".to_owned()),
                default_base: None,
                branch_prefix: None,
                worktrees_dir: wt_dir,
            },
        )
        .unwrap();

        let store = Store::open_in_memory().unwrap();
        let registered = register_project(&store, &repo.path, ProjectKind::Repo).unwrap();
        let linked = registered
            .workspaces
            .iter()
            .find(|w| !w.is_main)
            .unwrap()
            .clone();

        // Pin the linked workspace name, rename its branch in git, and verify pinned name stays.
        store.rename_workspace(&linked.id, "pinned-label").unwrap();
        Git::new(&created.path)
            .run(["branch", "-m", "ephemeral", "renamed-branch"])
            .unwrap();

        let after_branch_rename = sync_workspaces(&store, &registered.project).unwrap();
        let synced_linked = after_branch_rename
            .iter()
            .find(|w| w.id == linked.id)
            .unwrap();
        assert_eq!(synced_linked.branch.as_deref(), Some("renamed-branch"));
        assert_eq!(synced_linked.name, "pinned-label");
        assert!(synced_linked.name_pinned);
        assert!(!synced_linked.missing);

        // Delete the checkout folder outside sorcar and sync again: workspace must be marked missing.
        fs::remove_dir_all(&created.path).unwrap();
        let after_delete = sync_workspaces(&store, &registered.project).unwrap();
        assert_eq!(after_delete.len(), 2);
        let missing_ws = after_delete.iter().find(|w| w.id == linked.id).unwrap();
        assert!(missing_ws.missing);
        assert_eq!(missing_ws.name, "pinned-label");
    }

    #[test]
    fn ws_011_unpinned_workspace_follows_git_branch_rename_on_sync() {
        let repo = TestRepo::with_commit();
        let wt_dir = repo.dir.path().join("worktrees");
        let created = create(
            &repo.path,
            CreateOptions {
                name: "old-name".to_owned(),
                branch: None,
                base: Some("main".to_owned()),
                default_base: None,
                branch_prefix: None,
                worktrees_dir: wt_dir,
            },
        )
        .unwrap();

        let store = Store::open_in_memory().unwrap();
        let registered = register_project(&store, &repo.path, ProjectKind::Repo).unwrap();
        let linked = registered
            .workspaces
            .iter()
            .find(|w| !w.is_main)
            .unwrap()
            .clone();
        assert_eq!(linked.name, "old-name");

        Git::new(&created.path)
            .run(["branch", "-m", "old-name", "new-name"])
            .unwrap();
        let synced = sync_workspaces(&store, &registered.project).unwrap();
        let updated = synced.iter().find(|w| w.id == linked.id).unwrap();
        assert_eq!(updated.branch.as_deref(), Some("new-name"));
        assert_eq!(updated.name, "new-name");
    }

    #[test]
    fn ws_001_register_repo_on_non_repo_fails_and_registers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let non_repo = dunce(dir.path()).join("not-a-repo");
        fs::create_dir_all(&non_repo).unwrap();

        let store = Store::open_in_memory().unwrap();
        let err = register_project(&store, &non_repo, ProjectKind::Repo).unwrap_err();
        assert_eq!(err.code(), ErrorCode::Git);
        assert!(store.list_projects().unwrap().is_empty());
        assert!(store.list_workspaces(None).unwrap().is_empty());
    }
}
