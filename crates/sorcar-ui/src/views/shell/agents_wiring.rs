//! Runtime bridge, chat tabs and board tabs.
use gpui::Context;

use crate::model::bridge::SharedBridge;
use crate::model::layout::{Tab, TabId, TabKind};

use super::{Shell, tab_kind_key};

impl Shell {
    /// Connects the shell to the runtime; chat and board tabs need it.
    pub fn set_bridge(&mut self, bridge: SharedBridge) {
        self.bridge = Some(bridge);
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
        self.open_tab_of("Chat", TabKind::Chat { chat_id, cwd }, cx)
    }

    /// Opens an orchestration board tab for `run_id` (the run picker when `None`).
    pub fn open_board(&mut self, run_id: Option<String>, cx: &mut Context<Self>) -> TabId {
        self.open_tab_of("Board", TabKind::Board { run_id }, cx)
    }
}
