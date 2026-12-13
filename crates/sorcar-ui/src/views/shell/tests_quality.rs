use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use gpui::TestAppContext;
use sorcar_core::{CoreError, ErrorCode, ProjectKind, error::Result, store::Store};
use sorcar_git::{
    Git,
    commit::CommitResult,
    diff::DiffContent,
    status::{GitStatus, read_status},
};

use crate::model::{
    layout::LayoutTreeExt, shell::workspace_actions::WorkspaceActions, source_control::GitOps,
};
use crate::views::status_bar::StatusSegment;

use super::tests::init_git_repo;
use super::{RightSidebarTab, Shell};

struct GitFixture {
    status: GitStatus,
    reads: AtomicUsize,
    delay: Duration,
    started: Option<mpsc::Sender<()>>,
    finished: AtomicBool,
}

impl GitOps for GitFixture {
    fn stage(&self, _paths: &[String]) -> Result<()> {
        unreachable!()
    }
    fn unstage(&self, _paths: &[String]) -> Result<()> {
        unreachable!()
    }
    fn discard(&self, _path: &str) -> Result<()> {
        unreachable!()
    }
    fn commit(&self, _message: &str) -> Result<CommitResult> {
        unreachable!()
    }
    fn status(&self) -> Result<GitStatus> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(started) = &self.started {
            started.send(()).expect("test waiting for the Git read");
        }
        std::thread::sleep(self.delay);
        self.finished.store(true, Ordering::SeqCst);
        Ok(self.status.clone())
    }
    fn file_diff(&self, _path: &str, _staged: bool) -> Result<DiffContent> {
        Err(CoreError::new(ErrorCode::Git, "test diff failure"))
    }
}

fn workspace_store(repo: &std::path::Path) -> Rc<Store> {
    let store = Rc::new(Store::open_in_memory().expect("store"));
    let project = WorkspaceActions::new(&store)
        .register_project(repo, ProjectKind::Repo)
        .unwrap();
    store
        .set_active_workspace(Some(&project.workspaces[0].id))
        .unwrap();
    store
}

#[test]
fn qual_006_shell_draws_during_source_control_refresh() {
    let dispatcher = gpui::TestDispatcher::new(0);
    let mut cx = TestAppContext::build(dispatcher.clone(), Some("qual_006_shell_draws"));
    let (started, waiting) = mpsc::channel();
    let (_temp, repo) = init_git_repo();
    let store = workspace_store(&repo);
    let ops = Arc::new(GitFixture {
        status: read_status(&Git::new(&repo), 100).unwrap(),
        reads: AtomicUsize::new(0),
        delay: Duration::from_secs(2),
        started: Some(started),
        finished: AtomicBool::new(false),
    });
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    shell.update(visual, |shell, cx| {
        shell.workspace_reads.test_git_ops = Some(ops.clone());
        shell.set_right_sidebar_tab(RightSidebarTab::SourceControl, cx);
        shell.attach_store_in(store, cx);
    });

    // Pump only background tasks on the worker, so GPUI can draw on the test thread.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while ops.reads.load(Ordering::SeqCst) == 0 {
                if !dispatcher.tick(true) {
                    break;
                }
            }
        });
        waiting
            .recv_timeout(Duration::from_secs(1))
            .expect("background Git read started");
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("source-control-loading").is_some());
        shell.update(visual, |shell, cx| {
            shell.toggle_left_sidebar();
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("left-sidebar").is_none());
        assert!(visual.debug_bounds("source-control-loading").is_some());
        assert!(!ops.finished.load(Ordering::SeqCst));
    });
    visual.run_until_parked();
    assert_eq!(ops.reads.load(Ordering::SeqCst), 1);
    assert!(visual.debug_bounds("source-control-loading").is_none());
    cx.quit();
}

#[gpui::test]
fn qual_009_diff_tab_renders_backend_error(cx: &mut TestAppContext) {
    let (_temp, repo) = init_git_repo();
    let ops = Arc::new(GitFixture {
        status: read_status(&Git::new(&repo), 100).unwrap(),
        reads: AtomicUsize::new(0),
        delay: Duration::ZERO,
        started: None,
        finished: AtomicBool::new(false),
    });
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.workspace_reads.test_git_ops = Some(ops);
        shell
    });
    shell.update(visual, |shell, cx| shell.open_diff("README.md", false, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("diff-error").is_some());
    assert!(shell.read_with(visual, |shell, cx| {
        let tab = shell.layout.active_tab().unwrap();
        let diff = shell.diff_view(&tab.id).unwrap().read(cx);
        diff.error_message().as_deref() == Some("test diff failure")
    }));
}

#[gpui::test]
fn qual_023_layout_regions_and_segment_settings(cx: &mut TestAppContext) {
    let (_temp, repo) = init_git_repo();
    let store = workspace_store(&repo);
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.attach_store_in(store.clone(), cx);
        shell
    });
    visual.run_until_parked();
    for selector in [
        "titlebar",
        "left-sidebar",
        "tab-bar",
        "pane",
        "right-sidebar",
        "status-bar",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    let segments = [
        "status-workspace",
        "status-branch",
        "status-accounts",
        "status-agent-attention",
    ];
    let positions = segments.map(|selector| visual.debug_bounds(selector).unwrap().origin.x);
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));

    let settings = visual.debug_bounds("status-settings").unwrap();
    visual.simulate_click(settings.center(), gpui::Modifiers::default());
    let toggle = visual.debug_bounds("toggle-status-branch").unwrap();
    visual.simulate_click(toggle.center(), gpui::Modifiers::default());
    assert!(visual.debug_bounds("status-branch").is_none());
    assert!(visual.debug_bounds("status-accounts").is_some());
    let hidden: std::collections::BTreeSet<String> = store
        .get_app_state_json(super::SETTINGS_KEY)
        .unwrap()
        .unwrap();
    assert!(hidden.contains(StatusSegment::Branch.id()));
    assert_eq!(
        shell.read_with(visual, |shell, _| shell.status_bar.hidden.clone()),
        hidden
    );
}
