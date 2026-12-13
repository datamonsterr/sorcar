//! Runtime bridge, chat tabs and board tabs.
use gpui::Context;
use serde_json::json;
use sorcar_orchestration::model::Dispatch;

use crate::model::bridge::SharedBridge;
use crate::model::layout::{Tab, TabId, TabKind};

use super::{Shell, tab_kind_key};

impl Shell {
    /// Connects the shell to the runtime; chat and board tabs need it.
    pub fn set_bridge(&mut self, bridge: SharedBridge, cx: &mut Context<Self>) {
        self.bridge = Some(bridge);
        self.poll_so_workspaces(cx);
        self.poll_account_headroom(cx);
    }

    /// Polls current orchestration dispatches and refreshes transient SO workspaces.
    pub fn poll_so_workspaces(&mut self, cx: &mut Context<Self>) {
        let Some(bridge) = self.bridge.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                let bridge_call = bridge.clone();
                let reply = cx
                    .background_executor()
                    .spawn(async move { bridge_call.call("orchestration.worker-list", json!({})) })
                    .await;
                if let Ok(value) = reply
                    && let Ok(dispatches) = serde_json::from_value::<Vec<Dispatch>>(value)
                {
                    let run_id = dispatches
                        .first()
                        .map(|d| d.run_id.clone())
                        .unwrap_or_default();
                    let workspaces =
                        crate::model::shell::so_worktrees::so_workspaces(&run_id, &dispatches);
                    if this
                        .update(cx, |shell, cx| shell.set_so_workspaces(workspaces, cx))
                        .is_err()
                    {
                        break;
                    }
                } else if this.update(cx, |_, _| ()).is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
            }
        })
        .detach();
    }

    fn poll_account_headroom(&self, cx: &mut Context<Self>) {
        let Some(bridge) = &self.bridge else {
            return;
        };
        let bridge = bridge.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let bridge = bridge.clone();
                let accounts = cx
                    .background_executor()
                    .spawn(async move {
                        bridge.call("so.status", json!({})).ok().and_then(|value| {
                            serde_json::from_value::<sorcar_agents::accounts::StatusBar>(value).ok()
                        })
                    })
                    .await;
                if this
                    .update(cx, |shell, cx| {
                        shell.status_bar.accounts = accounts;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
            }
        })
        .detach();
    }

    /// The runtime bridge, when connected.
    pub fn bridge(&self) -> Option<&SharedBridge> {
        self.bridge.as_ref()
    }

    pub(super) fn open_tab_of(
        &mut self,
        title: &str,
        kind: TabKind,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = self.next_tab_id(tab_kind_key(&kind));
        let tab = Tab {
            id: id.clone(),
            title: title.into(),
            kind,
        };
        if let Some(pane) = self.layout.panes.get_mut(&self.layout.focused_pane) {
            pane.active_tab = Some(tab.id.clone());
            pane.tabs.push(tab);
        }
        self.ensure_tab_view(&id, cx);
        cx.notify();
        id
    }

    /// Opens a chat tab: an existing chat when `chat_id` is set, else a new one in `cwd`.
    pub fn open_chat(
        &mut self,
        chat_id: Option<String>,
        cwd: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> TabId {
        let cwd = cwd.into();
        let id = self.open_tab_of(
            "Chat",
            TabKind::Chat {
                chat_id: chat_id.clone(),
                cwd,
            },
            cx,
        );
        self.maybe_timeline(&id, chat_id, cx);
        self.persist_workspace_layouts();
        id
    }

    /// Opens an orchestration board tab for `run_id` (the run picker when `None`).
    pub fn open_board(&mut self, run_id: Option<String>, cx: &mut Context<Self>) -> TabId {
        self.open_tab_of("Board", TabKind::Board { run_id }, cx)
    }
}

impl Shell {
    pub(super) fn ensure_runtime_panel(&mut self, tab: Tab, cx: &mut Context<Self>) {
        use crate::views::workers::{OpenWorkspace, WorkerChat, Workers};
        use gpui::AppContext as _;
        let Some(bridge) = self.bridge.clone() else {
            return;
        };
        if tab.kind == TabKind::Settings {
            self.panels.settings.entry(tab.id).or_insert_with(|| {
                let settings = cx.new(|cx| crate::views::settings::Settings::new(bridge, cx));
                cx.subscribe(
                    &settings,
                    |shell, _, login: &crate::views::settings::ManualLogin, cx| {
                        let id = shell.open_terminal(".", cx);
                        if let Some(pane) = shell.terminals.get(&id) {
                            pane.update(cx, |terminal, _| {
                                terminal.discard_persistence();
                                terminal.surface_mut().write_input(login.0.as_bytes());
                            });
                        }
                    },
                )
                .detach();
                settings
            });
        } else if let std::collections::btree_map::Entry::Vacant(entry) =
            self.panels.workers.entry(tab.id)
        {
            let view = cx.new(|cx| {
                Workers::new(
                    bridge,
                    matches!(tab.kind, TabKind::Timeline { .. }),
                    if let TabKind::WorkerChat { run } = &tab.kind {
                        Some(run.clone())
                    } else {
                        None
                    },
                    if let TabKind::Timeline { chat } = tab.kind {
                        chat
                    } else {
                        None
                    },
                    cx,
                )
            });
            cx.subscribe(&view, |shell, _, path: &OpenWorkspace, cx| {
                let existing = shell
                    .sidebar
                    .groups
                    .iter()
                    .flat_map(|g| g.rows.iter())
                    .find(|r| r.workspace.path == path.0)
                    .map(|r| r.workspace.id.clone());
                if let Some(id) = existing {
                    shell.select_workspace(&id, cx);
                } else {
                    shell.add_project(path.0.clone(), cx);
                }
            })
            .detach();
            cx.subscribe(&view, |shell, _, request: &WorkerChat, cx| {
                shell.open_tab_of(
                    &format!("Chat · {}", request.0),
                    TabKind::WorkerChat {
                        run: request.0.clone(),
                    },
                    cx,
                );
            })
            .detach();
            entry.insert(view);
        }
    }
}

impl Shell {
    pub(super) fn toggle_auto_timeline(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.panels.auto_timeline;
        if let Some(store) = &self.store
            && let Err(e) = store.set_app_state_json("ui.auto_timeline", &enabled)
        {
            self.inline_message = Some(e.to_string());
        } else {
            self.panels.auto_timeline = enabled;
            self.set_notice(if enabled {
                "Automatic Timeline enabled"
            } else {
                "Automatic Timeline disabled"
            });
        }
        cx.notify();
    }
    pub(super) fn maybe_timeline(
        &self,
        tab_id: &str,
        chat: Option<String>,
        cx: &mut Context<Self>,
    ) {
        use crate::model::layout::LayoutTreeExt as _;
        let (true, Some(bridge), Some(chat)) =
            (self.panels.auto_timeline, self.bridge.clone(), chat)
        else {
            return;
        };
        let tab_id = tab_id.to_owned();
        cx.spawn(async move |this, cx| {
            let params = json!({"chat":chat});
            let Ok(snapshot) = cx
                .background_executor()
                .spawn(async move { bridge.call("workers.snapshot", params) })
                .await
            else {
                return;
            };
            if snapshot["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row["depth"].as_u64().is_some_and(|depth| depth > 0))
                .take(2)
                .count()
                == 2
            {
                this.update(cx, |shell, cx| {
                    if shell.panels.auto_timeline
                        && let Some(tab) = shell.layout.active_tab()
                        && tab.id == tab_id
                        && matches!(&tab.kind,TabKind::Chat{chat_id:Some(id),..} if *id==chat)
                    {
                        shell.open_tab_of("Timeline", TabKind::Timeline { chat: Some(chat) }, cx);
                    }
                })
                .ok(); // ignore: shell closed
            }
        })
        .detach();
    }
}
