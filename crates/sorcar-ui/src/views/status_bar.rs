//! Bottom status bar and segment visibility settings.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, div, prelude::*, px, rgb};
use sorcar_ui_kit::{
    Button, ButtonStyle,
    theme::{Appearance, Palette, ThemeMode, resolve},
};

use crate::views::shell::Shell;

pub(crate) const SETTINGS_KEY: &str = "ui.status_bar.hidden";

/// A standard status bar segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusSegment {
    /// Current workspace.
    Workspace,
    /// Current Git branch.
    Branch,
    /// Accounts with low or exhausted headroom.
    Accounts,
    /// Agents waiting for attention.
    AgentAttention,
}

impl StatusSegment {
    const REGISTERED: [Self; 4] = [
        Self::Workspace,
        Self::Branch,
        Self::Accounts,
        Self::AgentAttention,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Workspace => "status-workspace",
            Self::Branch => "status-branch",
            Self::Accounts => "status-accounts",
            Self::AgentAttention => "status-agent-attention",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Branch => "Branch",
            Self::Accounts => "Account headroom",
            Self::AgentAttention => "Agent attention",
        }
    }
}

#[derive(Default)]
pub(crate) struct StatusBarState {
    pub(crate) hidden: BTreeSet<String>,
    pub(crate) settings_open: bool,
    pub(crate) accounts: Option<sorcar_agents::accounts::StatusBar>,
}

/// Renders a status bar with current workspace and branch.
pub fn status_bar(workspace: &str, branch: &str) -> AnyElement {
    let theme = resolve(ThemeMode::Dark, Appearance::Dark);
    bar(&theme)
        .child(segment(StatusSegment::Workspace, workspace.to_owned()))
        .child(segment(StatusSegment::Branch, branch.to_owned()))
        .into_any_element()
}

pub(super) fn themed_status_bar(
    workspace: &str,
    branch: &str,
    shell: &Shell,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let attention = shell
        .sidebar_model()
        .agent_states
        .values()
        .filter(|state| {
            use crate::model::shell::sidebar::AgentState;
            matches!(state, AgentState::Waiting | AgentState::Failed)
        })
        .count();
    let mut status = bar(theme);
    for kind in StatusSegment::REGISTERED {
        if shell.status_bar.hidden.contains(kind.id()) {
            continue;
        }
        let label = match kind {
            StatusSegment::Workspace => workspace.to_owned(),
            StatusSegment::Branch => branch.to_owned(),
            StatusSegment::Accounts => match &shell.status_bar.accounts {
                Some(accounts) if accounts.daemon.connected => {
                    format!("Account warnings {}", accounts.warnings.len())
                }
                _ => "Accounts unavailable".to_owned(),
            },
            StatusSegment::AgentAttention => format!("Agent attention {attention}"),
        };
        status = status.child(segment(kind, label));
    }
    status = status.child(div().flex_1()).child(
        Button::render(
            "status-settings",
            "Status bar settings",
            ButtonStyle::Secondary,
            theme,
        )
        .on_click(cx.listener(|shell, _, _, cx| {
            shell.status_bar.settings_open = !shell.status_bar.settings_open;
            cx.notify();
        })),
    );
    div()
        .flex()
        .flex_col()
        .when(shell.status_bar.settings_open, |root| {
            root.child(render_settings(shell, theme, cx))
        })
        .child(status)
        .into_any_element()
}

fn render_settings(shell: &Shell, theme: &Palette, cx: &mut Context<Shell>) -> impl IntoElement {
    div()
        .flex()
        .gap_2()
        .p_2()
        .bg(rgb(theme.panel))
        .children(StatusSegment::REGISTERED.map(|kind| {
            let hidden = shell.status_bar.hidden.contains(kind.id());
            let action = if hidden { "Show" } else { "Hide" };
            Button::render(
                format!("toggle-{}", kind.id()),
                format!("{action} {}", kind.label()),
                ButtonStyle::Secondary,
                theme,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.set_status_segment_visible(kind, hidden, cx);
            }))
        }))
}

fn bar(theme: &Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id("status-bar")
        .debug_selector(|| "status-bar".to_owned())
        .min_h(px(24.0))
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .bg(rgb(theme.status_background()))
        .text_color(rgb(theme.status_text()))
}

fn segment(kind: StatusSegment, label: String) -> impl IntoElement {
    div()
        .id(kind.id())
        .debug_selector(move || kind.id().to_owned())
        .child(label)
}

impl Shell {
    /// Sets a status segment's visibility and saves it in the attached profile.
    pub fn set_status_segment_visible(
        &mut self,
        kind: StatusSegment,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        if visible {
            self.status_bar.hidden.remove(kind.id());
        } else {
            self.status_bar.hidden.insert(kind.id().to_owned());
        }
        if let Some(store) = &self.store
            && let Err(error) = store.set_app_state_json(SETTINGS_KEY, &self.status_bar.hidden)
        {
            self.inline_message = Some(error.to_string());
        }
        cx.notify();
    }
}
