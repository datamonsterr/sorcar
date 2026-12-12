//! Projection of live orchestration dispatches into transient workspaces.
use sorcar_core::{ProjectId, SoOwner, Workspace, WorkspaceId};
use sorcar_orchestration::model::Dispatch;
use std::path::PathBuf;

/// Builds transient workspaces for dispatches that still own an SO worktree.
pub fn so_workspaces(run_id: &str, dispatches: &[Dispatch]) -> Vec<Workspace> {
    dispatches
        .iter()
        .filter_map(|dispatch| {
            if !dispatch.status.is_live() {
                return None;
            }
            let path = dispatch.worktree.as_ref()?;
            Some(Workspace {
                id: WorkspaceId(format!("so:{}", dispatch.so_run_id)),
                project_id: ProjectId("so".into()),
                name: dispatch
                    .branch
                    .clone()
                    .unwrap_or_else(|| dispatch.task_id.to_string()),
                name_pinned: false,
                branch: dispatch.branch.clone(),
                path: PathBuf::from(path),
                is_main: false,
                missing: false,
                unread: false,
                so_owner: Some(SoOwner {
                    run_id: run_id.into(),
                    task_id: dispatch.task_id.clone(),
                    so_run_id: dispatch.so_run_id.clone(),
                    branch: dispatch.branch.clone(),
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sorcar_core::store::Store;
    use sorcar_orchestration::backend::{SoEvent, SoEventKind};
    use sorcar_orchestration::engine::{
        Orchestrator, RunCreateInput, TaskCreateInput, WorkerListInput, WorkerStartInput,
    };
    use sorcar_orchestration::fake::FakeBackend;

    #[tokio::test]
    async fn orch_008_worktree_created_adds_so_owned_workspace_linked_to_task() {
        let engine = Orchestrator::new(FakeBackend::new(), Store::open_in_memory().expect("store"));
        let run = engine
            .run_create(RunCreateInput {
                objective: "ship".into(),
                from: None,
                cwd: Some("/repo".into()),
            })
            .await
            .expect("run");
        let task = engine
            .task_create(TaskCreateInput {
                run: Some(run.id.clone()),
                spec: "work".into(),
                ..Default::default()
            })
            .await
            .expect("task");
        let started = engine
            .worker_start(WorkerStartInput {
                task: Some(task.id.clone()),
                ..Default::default()
            })
            .await
            .expect("dispatch");
        engine
            .handle_event(SoEvent {
                id: "ev_worktree".into(),
                session_id: "sess".into(),
                run_id: Some(started.so_run_id.clone()),
                ts_ms: 1,
                kind: SoEventKind::WorktreeCreated,
                data: serde_json::json!({"path":"/repo/workers/task-a", "branch":"so/task-a"}),
            })
            .await
            .expect("event");
        let dispatches = engine
            .worker_list(WorkerListInput {
                run: Some(run.id.clone()),
                limit: None,
            })
            .await
            .expect("list");
        let workspaces = so_workspaces(&run.id, &dispatches);
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].path, PathBuf::from("/repo/workers/task-a"));
        assert!(workspaces[0].is_so_owned());
        assert_eq!(
            workspaces[0]
                .so_owner
                .as_ref()
                .map(|owner| owner.task_id.as_str()),
            Some(task.id.as_str())
        );
    }

    #[tokio::test]
    async fn orch_008_worktree_removed_drops_workspace_without_git_remove() {
        let engine = Orchestrator::new(FakeBackend::new(), Store::open_in_memory().expect("store"));
        let run = engine
            .run_create(RunCreateInput {
                objective: "ship".into(),
                from: None,
                cwd: Some("/repo".into()),
            })
            .await
            .expect("run");
        let task = engine
            .task_create(TaskCreateInput {
                run: Some(run.id.clone()),
                spec: "work".into(),
                ..Default::default()
            })
            .await
            .expect("task");
        let started = engine
            .worker_start(WorkerStartInput {
                task: Some(task.id.clone()),
                ..Default::default()
            })
            .await
            .expect("dispatch");
        for (id, kind, data) in [
            (
                "ev_created",
                "worktree_created",
                serde_json::json!({"path":"/repo/workers/task-a", "branch":"so/task-a"}),
            ),
            ("ev_removed", "worktree_removed", serde_json::json!({})),
        ] {
            engine
                .handle_event(SoEvent {
                    id: id.into(),
                    session_id: "sess".into(),
                    run_id: Some(started.so_run_id.clone()),
                    ts_ms: 1,
                    kind: SoEventKind::from_wire(kind),
                    data,
                })
                .await
                .expect("event");
        }
        let dispatches = engine
            .worker_list(WorkerListInput {
                run: Some(run.id.clone()),
                limit: None,
            })
            .await
            .expect("list");
        assert!(so_workspaces(&run.id, &dispatches).is_empty());
    }
}
