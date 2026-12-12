//! Orchestration board view: renders `sorcar_orchestration::board::BoardModel` (UI-011).
use gpui::{Context, IntoElement, Render, Window, div, prelude::*};

use crate::model::bridge::SharedBridge;

/// One board tab.
#[allow(dead_code)] // scaffold: the board view unit uses every field
pub struct BoardView {
    pub(crate) bridge: SharedBridge,
    pub(crate) run_id: Option<String>,
}

impl BoardView {
    /// A board for `run_id` (or the run picker when `None`).
    pub fn new(bridge: SharedBridge, run_id: Option<String>, _cx: &mut Context<Self>) -> Self {
        Self { bridge, run_id }
    }
}

impl Render for BoardView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().p_4().child("Board")
    }
}
