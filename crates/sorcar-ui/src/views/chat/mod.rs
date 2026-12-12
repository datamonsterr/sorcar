//! Agent chat view: renders `sorcar_agents::view::ChatViewModel` from the runtime's `chat.*` methods.
use gpui::{Context, IntoElement, Render, Window, div, prelude::*};

use crate::model::bridge::SharedBridge;

/// One chat tab.
#[allow(dead_code)] // scaffold: the chat view unit uses every field
pub struct ChatView {
    pub(crate) bridge: SharedBridge,
    pub(crate) chat_id: Option<String>,
    pub(crate) cwd: String,
}

impl ChatView {
    /// A chat view for `chat_id` (or a new chat in `cwd` when `None`).
    pub fn new(
        bridge: SharedBridge,
        chat_id: Option<String>,
        cwd: String,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            bridge,
            chat_id,
            cwd,
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().p_4().child("Chat")
    }
}
