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

    fn open_tab_of(&mut self, title: &str, kind: TabKind, cx: &mut Context<Self>) -> TabId {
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
        let id = self.open_tab_of("Chat", TabKind::Chat { chat_id, cwd }, cx);
        self.persist_workspace_layouts();
        id
    }

    /// Opens an orchestration board tab for `run_id` (the run picker when `None`).
    pub fn open_board(&mut self, run_id: Option<String>, cx: &mut Context<Self>) -> TabId {
        self.open_tab_of("Board", TabKind::Board { run_id }, cx)
    }
}
