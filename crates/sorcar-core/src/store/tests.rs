use std::path::PathBuf;

use crate::naming::DISPLAY_NAME_MAX_CHARS;
use crate::paths::db_path;
use crate::types::{Project, ProjectId, ProjectKind, Workspace, WorkspaceId, WorkspaceSelector};
use crate::{ErrorCode, store::Store, store::selector_suggestions};

fn sample_project(id: &str, root: PathBuf, kind: ProjectKind) -> Project {
    Project {
        id: ProjectId(id.to_owned()),
        name: "app".to_owned(),
        root,
        kind,
        default_base: Some("origin/main".to_owned()),
    }
}

fn sample_workspace(
    id: &str,
    project_id: &str,
    name: &str,
    branch: Option<&str>,
    path: PathBuf,
    is_main: bool,
) -> Workspace {
    Workspace {
        id: WorkspaceId(id.to_owned()),
        project_id: ProjectId(project_id.to_owned()),
        name: name.to_owned(),
        name_pinned: false,
        branch: branch.map(str::to_owned),
        path,
        is_main,
        missing: false,
        unread: false,
        so_owner: None,
    }
}

#[test]
fn migrations_are_idempotent_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_path(dir.path());
    let expected_version = u32::try_from(super::migrations::MIGRATIONS.len()).unwrap();

    let store1 = Store::open(&db).unwrap();
    assert_eq!(store1.schema_version().unwrap(), expected_version);
    store1.set_app_state("k", "v").unwrap();
    drop(store1);

    let store2 = Store::open(&db).unwrap();
    assert_eq!(store2.schema_version().unwrap(), expected_version);
    assert_eq!(store2.get_app_state("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn project_and_workspace_crud_and_app_state() {
    let store = Store::open_in_memory().unwrap();
    let root = tempfile::tempdir().unwrap();
    let p_repo = sample_project("repo:1", root.path().join("r1"), ProjectKind::Repo);
    let p_folder = sample_project("folder:1", root.path().join("f1"), ProjectKind::Folder);

    store.insert_project(&p_repo).unwrap();
    store.insert_project(&p_folder).unwrap();
    assert_eq!(
        store.insert_project(&p_repo).unwrap_err().code(),
        ErrorCode::Conflict
    );
    assert_eq!(store.list_projects().unwrap().len(), 2);
    assert_eq!(
        store.get_project(&ProjectId::repo("1")).unwrap(),
        Some(p_repo.clone())
    );

    let w1 = sample_workspace(
        "ws:1",
        "repo:1",
        "main",
        Some("main"),
        root.path().join("r1"),
        true,
    );
    let w2 = sample_workspace(
        "folder:1",
        "folder:1",
        "f1",
        None,
        root.path().join("f1"),
        true,
    );
    store.upsert_workspace(&w1).unwrap();
    store.upsert_workspace(&w2).unwrap();

    store
        .set_app_state_json("window", &vec![1u32, 2, 3])
        .unwrap();
    assert_eq!(
        store.get_app_state_json::<Vec<u32>>("window").unwrap(),
        Some(vec![1, 2, 3])
    );

    assert!(store.remove_project(&ProjectId::repo("1")).unwrap());
    assert!(!store.remove_project(&ProjectId::repo("1")).unwrap());
    assert!(
        store
            .get_workspace(&WorkspaceId("ws:1".into()))
            .unwrap()
            .is_none()
    );
    assert_eq!(store.list_workspaces(None).unwrap(), vec![w2]);
}

#[test]
fn ws_003_store_sanitises_display_name_bidi_and_length() {
    let store = Store::open_in_memory().unwrap();
    let root = tempfile::tempdir().unwrap();
    let pid = ProjectId::repo("p1");
    store
        .insert_project(&sample_project(
            "repo:p1",
            root.path().to_path_buf(),
            ProjectKind::Repo,
        ))
        .unwrap();

    let bidi_ws = sample_workspace(
        "ws:bidi",
        "repo:p1",
        "Review \u{202e}exe.txt",
        Some("feat"),
        root.path().join("wt1"),
        true,
    );
    store.upsert_workspace(&bidi_ws).unwrap();
    assert_eq!(
        store
            .get_workspace(&WorkspaceId("ws:bidi".into()))
            .unwrap()
            .unwrap()
            .name,
        "Review exe.txt"
    );

    let long_name = format!("{}👨‍👩‍👧‍👦 tail", "a".repeat(119));
    let long_ws = sample_workspace(
        "ws:long",
        "repo:p1",
        &long_name,
        Some("feat-2"),
        root.path().join("wt2"),
        false,
    );
    store.upsert_workspace(&long_ws).unwrap();
    let stored = store
        .get_workspace(&WorkspaceId("ws:long".into()))
        .unwrap()
        .unwrap();
    assert_eq!(stored.name, "a".repeat(119));
    assert!(stored.name.chars().count() <= DISPLAY_NAME_MAX_CHARS);
    assert_eq!(store.list_workspaces(Some(&pid)).unwrap().len(), 2);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn ws_010_lists_per_project_and_resolves_selectors() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();

    let p1 = ProjectId::repo("p1");
    let p2 = ProjectId::repo("p2");
    let p1_root = dir.path().join("p1");
    let p2_root = dir.path().join("p2");
    std::fs::create_dir_all(p1_root.join("nested").join("sub")).unwrap();
    std::fs::create_dir_all(p2_root.join("wt")).unwrap();

    store
        .insert_project(&sample_project(
            "repo:p1",
            p1_root.clone(),
            ProjectKind::Repo,
        ))
        .unwrap();
    store
        .insert_project(&sample_project(
            "repo:p2",
            p2_root.clone(),
            ProjectKind::Repo,
        ))
        .unwrap();

    let w1 = sample_workspace("w1", "repo:p1", "main", Some("main"), p1_root.clone(), true);
    let w2 = sample_workspace(
        "w2",
        "repo:p1",
        "nested",
        Some("feat/nested"),
        p1_root.join("nested"),
        false,
    );
    let w3 = sample_workspace(
        "w3",
        "repo:p2",
        "main",
        Some("other"),
        p2_root.join("wt"),
        true,
    );

    store.upsert_workspace(&w1).unwrap();
    store.upsert_workspace(&w2).unwrap();
    store.upsert_workspace(&w3).unwrap();
    store.set_active_workspace(Some(&w2.id)).unwrap();

    let p1_list = store.list_workspaces(Some(&p1)).unwrap();
    assert_eq!(p1_list.len(), 2);
    assert!(p1_list.iter().all(|w| w.project_id == p1));
    assert_eq!(p1_list[0].id, w1.id);
    assert_eq!(p1_list[1].id, w2.id);
    let p2_list = store.list_workspaces(Some(&p2)).unwrap();
    assert_eq!(p2_list, vec![w3.clone()]);

    // 'active'
    assert_eq!(store.resolve_workspace("active", None).unwrap().id, w2.id);
    // 'current' picks deepest containing cwd (p1_root/nested beats p1_root)
    let nested_sub = p1_root.join("nested").join("sub");
    assert_eq!(
        store
            .resolve_workspace("current", Some(&nested_sub))
            .unwrap()
            .id,
        w2.id
    );
    // 'path:<abs>'
    let path_sel = format!("path:{}", p2_root.join("wt").display());
    assert_eq!(store.resolve_workspace(&path_sel, None).unwrap().id, w3.id);
    // 'branch:<name>'
    assert_eq!(
        store
            .resolve_workspace("branch:feat/nested", None)
            .unwrap()
            .id,
        w2.id
    );
    // 'id:<id>'
    assert_eq!(store.resolve_workspace("id:w1", None).unwrap().id, w1.id);
    // Bare id and unique bare name
    assert_eq!(store.resolve_workspace("w3", None).unwrap().id, w3.id);
    assert_eq!(store.resolve_workspace("nested", None).unwrap().id, w2.id);

    // Ambiguous bare name ('main' exists in both p1 and p2)
    assert_eq!(
        store.resolve_workspace("main", None).unwrap_err().code(),
        ErrorCode::Ambiguous
    );
    // Ambiguous branch ('shared' in both p1 and p2)
    let w4 = sample_workspace(
        "w4",
        "repo:p2",
        "shared-p2",
        Some("feat/nested"),
        p2_root.join("wt2"),
        false,
    );
    store.upsert_workspace(&w4).unwrap();
    assert_eq!(
        store
            .resolve_workspace("branch:feat/nested", None)
            .unwrap_err()
            .code(),
        ErrorCode::Ambiguous
    );
    // Ambiguous 'current' when two workspaces share the exact same path
    let dup = sample_workspace(
        "folder:dup",
        "repo:p2",
        "dup-folder",
        None,
        p1_root.join("nested"),
        false,
    );
    store.upsert_workspace(&dup).unwrap();
    assert_eq!(
        store
            .resolve_workspace("current", Some(&nested_sub))
            .unwrap_err()
            .code(),
        ErrorCode::Ambiguous
    );
    // NotFound
    assert_eq!(
        store
            .resolve_workspace("branch:nope", None)
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        store
            .resolve_workspace("current", Some(&dir.path().join("outside")))
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
    // InvalidArgument
    assert_eq!(
        WorkspaceSelector::parse("").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        WorkspaceSelector::parse("id:   ").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        WorkspaceSelector::parse("path:relative")
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn ws_011_rename_trims_pins_rejects_blank_and_unpins_to_branch() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    store
        .insert_project(&sample_project(
            "repo:p1",
            dir.path().to_path_buf(),
            ProjectKind::Repo,
        ))
        .unwrap();
    let w = sample_workspace(
        "w1",
        "repo:p1",
        "feat-a",
        Some("feat-a"),
        dir.path().join("wt"),
        false,
    );
    store.upsert_workspace(&w).unwrap();

    let renamed = store.rename_workspace(&w.id, "  spaced  ").unwrap();
    assert_eq!(renamed.name, "spaced");
    assert!(renamed.name_pinned);

    for blank in ["", "   ", "\u{202e}"] {
        let err = store.rename_workspace(&w.id, blank).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument);
        let unchanged = store.get_workspace(&w.id).unwrap().unwrap();
        assert_eq!(unchanged.name, "spaced");
        assert!(unchanged.name_pinned);
    }

    let unpinned = store.clear_workspace_name_pin(&w.id).unwrap();
    assert!(!unpinned.name_pinned);
    assert_eq!(unpinned.name, "feat-a");
}

#[test]
fn ws_021_unread_marker_toggles_and_shows_in_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    store
        .insert_project(&sample_project(
            "repo:p1",
            dir.path().to_path_buf(),
            ProjectKind::Repo,
        ))
        .unwrap();
    let w = sample_workspace(
        "w1",
        "repo:p1",
        "main",
        Some("main"),
        dir.path().to_path_buf(),
        true,
    );
    store.upsert_workspace(&w).unwrap();
    assert!(!store.list_workspaces(None).unwrap()[0].unread);

    store.set_unread(&w.id, true).unwrap();
    assert!(store.list_workspaces(None).unwrap()[0].unread);

    store.set_unread(&w.id, false).unwrap();
    assert!(!store.list_workspaces(None).unwrap()[0].unread);
}

#[test]
fn ws_022_workspaces_and_active_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_path(dir.path());
    let pid = ProjectId::repo("p1");

    let w1 = sample_workspace(
        "w1",
        "repo:p1",
        "main",
        Some("main"),
        dir.path().join("w1"),
        true,
    );
    let w2 = sample_workspace(
        "w2",
        "repo:p1",
        "task-a",
        Some("task-a"),
        dir.path().join("w2"),
        false,
    );
    let w3 = sample_workspace(
        "w3",
        "repo:p1",
        "task-b",
        Some("task-b"),
        dir.path().join("w3"),
        false,
    );

    {
        let store = Store::open(&db).unwrap();
        store
            .insert_project(&sample_project(
                "repo:p1",
                dir.path().join("w1"),
                ProjectKind::Repo,
            ))
            .unwrap();
        store.upsert_workspace(&w1).unwrap();
        store.upsert_workspace(&w2).unwrap();
        store.upsert_workspace(&w3).unwrap();
        store.set_active_workspace(Some(&w2.id)).unwrap();
    }

    let reopened = Store::open(&db).unwrap();
    let list = reopened.list_workspaces(Some(&pid)).unwrap();
    assert_eq!(list, vec![w1, w2.clone(), w3]);
    assert_eq!(reopened.get_active_workspace().unwrap(), Some(w2));
}

#[test]
fn ws_010_name_selector_resolves_exact_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    store
        .insert_project(&sample_project(
            "repo:p1",
            dir.path().join("p1"),
            ProjectKind::Repo,
        ))
        .unwrap();

    let w1 = sample_workspace("w1", "repo:p1", "alpha", None, dir.path().join("w1"), true);
    let w2 = sample_workspace(
        "w2",
        "repo:p1",
        "alpha-two",
        None,
        dir.path().join("w2"),
        false,
    );
    store.upsert_workspace(&w1).unwrap();
    store.upsert_workspace(&w2).unwrap();

    assert_eq!(
        WorkspaceSelector::parse("name:alpha").unwrap(),
        WorkspaceSelector::Name("alpha".to_string())
    );
    assert_eq!(
        store.resolve_workspace("name:alpha", None).unwrap().id,
        w1.id
    );
    assert_eq!(
        store
            .resolve_workspace("name:missing", None)
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        WorkspaceSelector::parse("name:   ").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn ws_010_name_selector_ambiguous() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    for pid in ["repo:p1", "repo:p2"] {
        store
            .insert_project(&sample_project(
                pid,
                dir.path().join(pid.replace(':', "_")),
                ProjectKind::Repo,
            ))
            .unwrap();
    }
    store
        .upsert_workspace(&sample_workspace(
            "w1",
            "repo:p1",
            "main",
            None,
            dir.path().join("w1"),
            true,
        ))
        .unwrap();
    store
        .upsert_workspace(&sample_workspace(
            "w2",
            "repo:p2",
            "main",
            None,
            dir.path().join("w2"),
            true,
        ))
        .unwrap();

    assert_eq!(
        store
            .resolve_workspace("name:main", None)
            .unwrap_err()
            .code(),
        ErrorCode::Ambiguous
    );
}

#[test]
fn ws_010_project_selector_by_id_path_and_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let p1_root = dir.path().join("alpha");
    let p2_root = dir.path().join("beta");
    let p3_root = dir.path().join("gamma");
    std::fs::create_dir_all(&p1_root).unwrap();
    std::fs::create_dir_all(&p2_root).unwrap();
    std::fs::create_dir_all(&p3_root).unwrap();

    let mut p1 = sample_project("repo:p1", p1_root.clone(), ProjectKind::Repo);
    p1.name = "shared".to_string();
    let mut p2 = sample_project("repo:p2", p2_root.clone(), ProjectKind::Repo);
    p2.name = "shared".to_string();
    let mut p3 = sample_project("folder:p3", p3_root.clone(), ProjectKind::Folder);
    p3.name = "unique".to_string();

    store.insert_project(&p1).unwrap();
    store.insert_project(&p2).unwrap();
    store.insert_project(&p3).unwrap();

    // By exact id
    assert_eq!(store.resolve_project("repo:p1").unwrap().id, p1.id);
    // By absolute root path (including un-normalized segments)
    let dotted = p2_root.join(".").join("../beta");
    assert_eq!(
        store.resolve_project(&dotted.to_string_lossy()).unwrap().id,
        p2.id
    );
    // By exact unique name
    assert_eq!(store.resolve_project("unique").unwrap().id, p3.id);
    // Ambiguous name
    assert_eq!(
        store.resolve_project("shared").unwrap_err().code(),
        ErrorCode::Ambiguous
    );
    // Empty and missing
    assert_eq!(
        store.resolve_project("   ").unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        store.resolve_project("nope").unwrap_err().code(),
        ErrorCode::NotFound
    );
}

#[test]
fn ws_010_selector_suggestions() {
    assert_eq!(
        selector_suggestions("foo"),
        vec!["name:foo".to_string(), "branch:foo".to_string()]
    );
    // An absolute path on this OS (`/x/y` is relative on Windows).
    let absolute = std::env::temp_dir().join("x").display().to_string();
    assert_eq!(
        selector_suggestions(&absolute),
        vec![format!("path:{absolute}")]
    );
    assert!(selector_suggestions("active").is_empty());
    assert!(selector_suggestions("current").is_empty());
    assert!(selector_suggestions("id:w1").is_empty());
    assert!(selector_suggestions("path:/x/y").is_empty());
    assert!(selector_suggestions("branch:main").is_empty());
    assert!(selector_suggestions("name:foo").is_empty());
    assert!(selector_suggestions("   ").is_empty());
}
