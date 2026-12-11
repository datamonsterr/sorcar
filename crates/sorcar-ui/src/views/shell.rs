//! Main application shell view.
use crate::model::layout::{
    Layout, LayoutNode, LayoutTreeExt, SplitAxis, SplitDirection, Tab, TabKind, WorkspaceLayouts,
};
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, Render, Window, div, prelude::*,
    rgb,
};
use sorcar_core::store::Store;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

/// Content renderer registered for a tab kind.
pub trait TabContent: 'static {
    /// Renders one tab's content.
    fn render_tab(&mut self, tab: &Tab, window: &mut Window, cx: &mut Context<Shell>)
    -> AnyElement;
}

/// Content renderer for the right sidebar.
pub trait RightSidebarContent: 'static {
    /// Renders the selected right sidebar tab.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement;
}

/// GPUI application shell containing sidebars and a nested pane layout.
pub struct Shell {
    /// Current workspace pane layout.
    pub layout: Layout,
    left_visible: bool,
    right_visible: bool,
    tab_labels: BTreeMap<String, String>,
    tab_contents: BTreeMap<String, Box<dyn TabContent>>,
    right_sidebar_content: Option<Box<dyn RightSidebarContent>>,
    terminal_factory: Option<TerminalSurfaceFactory>,
    focus_handle: Option<FocusHandle>,
    workspace_layouts: WorkspaceLayouts,
    workspace_id: String,
    store: Option<Rc<Store>>,
}

/// Factory that creates a terminal surface for a terminal tab.
pub type TerminalSurfaceFactory =
    Arc<dyn Fn(&Tab) -> Box<dyn crate::views::terminal_slot::TerminalSurface> + Send + Sync>;

fn tab_kind_key(kind: &TabKind) -> &'static str {
    match kind {
        TabKind::Terminal { .. } => "terminal",
        TabKind::Editor { .. } => "editor",
        TabKind::Diff { .. } => "diff",
        TabKind::SourceControl => "source_control",
        TabKind::Placeholder => "placeholder",
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

impl Shell {
    /// Creates a shell with one pane and the standard sidebars.
    pub fn new() -> Self {
        Self {
            layout: Layout::new("pane-1"),
            left_visible: true,
            right_visible: true,
            tab_labels: BTreeMap::new(),
            tab_contents: BTreeMap::new(),
            right_sidebar_content: None,
            terminal_factory: None,
            focus_handle: None,
            workspace_layouts: WorkspaceLayouts::default(),
            workspace_id: "default".into(),
            store: None,
        }
    }
    /// Creates a shell with a GPUI focus handle.
    pub fn new_in(cx: &mut Context<Self>) -> Self {
        let mut shell = Self::new();
        shell.focus_handle = Some(cx.focus_handle());
        shell
    }
    /// Attaches the profile Store used to restore and persist workspace layouts.
    pub fn attach_store(&mut self, store: Rc<Store>) {
        if let Ok(Some(layouts)) = WorkspaceLayouts::restore(&store, "ui.workspace_layouts") {
            self.workspace_layouts = layouts;
            if let Some(active) = self.workspace_layouts.active_workspace.clone() {
                self.workspace_id = active.clone();
                if let Some(layout) = self.workspace_layouts.layouts.get(&active) {
                    self.layout = layout.clone();
                }
            }
        }
        self.store = Some(store);
    }
    /// Switches workspace and restores its saved pane layout.
    pub fn switch_workspace(&mut self, workspace: impl Into<String>) {
        let workspace = workspace.into();
        self.workspace_layouts
            .save_active(self.workspace_id.clone(), self.layout.clone());
        self.layout = self
            .workspace_layouts
            .switch_to(&workspace)
            .cloned()
            .unwrap_or_else(|| Layout::new("pane-1"));
        self.workspace_id = workspace;
        if let Some(store) = &self.store {
            let _ = self
                .workspace_layouts
                .persist(store, "ui.workspace_layouts");
        }
    }
    /// Registers a display title for a tab kind.
    pub fn register_tab_label(&mut self, kind: impl Into<String>, label: impl Into<String>) {
        self.tab_labels.insert(kind.into(), label.into());
    }
    /// Registers a custom renderer for the requested tab kind (`terminal`, `editor`, `diff`, or `source_control`).
    pub fn register_tab_content(&mut self, kind: impl Into<String>, content: impl TabContent) {
        self.tab_contents.insert(kind.into(), Box::new(content));
    }
    /// Attaches custom content to the right sidebar.
    pub fn attach_right_sidebar_content(&mut self, content: impl RightSidebarContent) {
        self.right_sidebar_content = Some(Box::new(content));
    }
    /// Installs the factory used to create terminal surfaces for terminal tabs.
    pub fn set_terminal_surface_factory(&mut self, factory: TerminalSurfaceFactory) {
        self.terminal_factory = Some(factory);
    }
    /// Creates a terminal surface for a tab using the installed factory.
    pub fn make_terminal_surface(
        &self,
        tab: &Tab,
    ) -> Option<Box<dyn crate::views::terminal_slot::TerminalSurface>> {
        self.terminal_factory.as_ref().map(|factory| factory(tab))
    }
    /// Reports whether the left sidebar is visible.
    pub fn left_sidebar_visible(&self) -> bool {
        self.left_visible
    }
    /// Reports whether the right sidebar is visible.
    pub fn right_sidebar_visible(&self) -> bool {
        self.right_visible
    }
    /// Toggles the left sidebar.
    pub fn toggle_left_sidebar(&mut self) {
        self.left_visible = !self.left_visible;
    }
    /// Toggles the right sidebar.
    pub fn toggle_right_sidebar(&mut self) {
        self.right_visible = !self.right_visible;
    }
    /// Adds a terminal tab in the focused pane.
    pub fn new_terminal(&mut self, cwd: impl Into<String>) {
        let n = self
            .layout
            .panes
            .values()
            .map(|pane| pane.tabs.len())
            .sum::<usize>()
            + 1;
        let tab = Tab {
            id: format!("terminal-{n}"),
            title: format!("Terminal {n}"),
            kind: TabKind::Terminal { cwd: cwd.into() },
        };
        if let Some(pane) = self.layout.panes.get_mut(&self.layout.focused_pane) {
            pane.active_tab = Some(tab.id.clone());
            pane.tabs.push(tab);
        }
    }
    /// Splits the focused pane to the right.
    pub fn split_right(&mut self) {
        let _ = self.layout.split(
            &self.layout.focused_pane.clone(),
            SplitDirection::Right,
            format!("pane-{}", self.layout.panes.len() + 1),
        );
    }
    /// Splits the focused pane downward.
    pub fn split_down(&mut self) {
        let _ = self.layout.split(
            &self.layout.focused_pane.clone(),
            SplitDirection::Down,
            format!("pane-{}", self.layout.panes.len() + 1),
        );
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let mut root = div()
            .track_focus(&focus_handle)
            .key_context("Shell")
            .on_action(
                cx.listener(|this, _: &crate::views::keys::SplitRight, _, cx| {
                    this.split_right();
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::views::keys::SplitDown, _, cx| {
                    this.split_down();
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::views::keys::ToggleLeftSidebar, _, cx| {
                    this.toggle_left_sidebar();
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::views::keys::ToggleRightSidebar, _, cx| {
                    this.toggle_right_sidebar();
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::views::keys::NewTerminal, _, cx| {
                    this.new_terminal(".");
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe0e0e0));
        let mut body = div().flex().flex_1().min_h_0();
        if self.left_visible {
            body = body.child(crate::views::sidebar::left_sidebar());
        }
        body = body.child(render_node(
            &self.layout.root,
            &self.layout,
            &self.tab_labels,
            &mut self.tab_contents,
            _window,
            cx,
        ));
        if self.right_visible {
            let sidebar = self
                .right_sidebar_content
                .as_mut()
                .map(|content| content.render_sidebar(_window, cx));
            body = body.child(sidebar.unwrap_or_else(crate::views::sidebar::right_sidebar));
        }
        root = root
            .child(body)
            .child(crate::views::status_bar::status_bar("sorcar", "main"));
        root
    }
}
impl Focusable for Shell {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.focus_handle
            .clone()
            .unwrap_or_else(|| cx.focus_handle())
    }
}

fn render_node(
    node: &LayoutNode,
    layout: &Layout,
    labels: &BTreeMap<String, String>,
    contents: &mut BTreeMap<String, Box<dyn TabContent>>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    match node {
        LayoutNode::Leaf(id) => {
            let pane = layout.panes.get(id);
            let mut tabs = div().flex().h(px(34.0)).bg(rgb(0x252526));
            if let Some(pane) = pane {
                for tab in &pane.tabs {
                    let label = labels
                        .get(&format!("{:?}", tab.kind))
                        .cloned()
                        .unwrap_or_else(|| tab.title.clone());
                    tabs = tabs.child(div().px_3().py_2().child(format!(
                        "{}{}",
                        label,
                        if pane.active_tab.as_deref() == Some(&tab.id) {
                            " ●"
                        } else {
                            ""
                        }
                    )));
                }
            }
            let active_tab = pane.and_then(|p| {
                p.active_tab
                    .as_ref()
                    .and_then(|active| p.tabs.iter().find(|tab| &tab.id == active))
            });
            let custom = active_tab.and_then(|tab| {
                let key = tab_kind_key(&tab.kind);
                contents
                    .get_mut(key)
                    .map(|content| content.render_tab(tab, window, cx))
            });
            let content = active_tab
                .map(|tab| match tab.kind {
                    TabKind::Terminal { .. } => "Terminal starting…",
                    TabKind::Editor { .. } => "Editor",
                    TabKind::Diff { .. } => "Diff",
                    TabKind::SourceControl => "Source Control",
                    TabKind::Placeholder => "Empty pane",
                })
                .unwrap_or("Empty pane");
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .border_1()
                .border_color(rgb(0x383838))
                .child(tabs)
                .child(
                    div()
                        .flex_1()
                        .p_4()
                        .child(custom.unwrap_or_else(|| div().child(content).into_any_element())),
                )
                .into_any_element()
        }
        LayoutNode::Split { axis, children, .. } => {
            let mut row = div().flex().flex_1().min_w_0().min_h_0();
            if *axis == SplitAxis::Vertical {
                row = row.flex_col();
            }
            for child in children {
                row = row.child(render_node(child, layout, labels, contents, window, cx));
            }
            row.into_any_element()
        }
    }
}
use gpui::px;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::model::layout::LayoutTabsExt;

    #[test]
    fn ui_001_shell_has_both_sidebars_and_pane_area() {
        let shell = Shell::new();
        assert!(shell.left_sidebar_visible());
        assert!(shell.right_sidebar_visible());
        assert_eq!(shell.layout.pane_order(), vec!["pane-1"]);
    }

    #[test]
    fn ui_005_switching_workspaces_restores_saved_layout() {
        let mut shell = Shell::new();
        shell.split_right();
        shell.switch_workspace("second");
        assert_eq!(shell.layout.pane_order().len(), 1);
        shell.switch_workspace("default");
        assert_eq!(shell.layout.pane_order().len(), 2);
    }

    #[gpui::test]
    async fn ui_001_window_shows_sidebars_pane_area_and_status_bar(cx: &mut gpui::TestAppContext) {
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Shell::new_in)))
            .await
            .expect("test window");
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let shell = window.root(&mut visual).expect("shell root");
        let state = shell.read_with(&visual, |shell, _| {
            (
                shell.left_sidebar_visible(),
                shell.right_sidebar_visible(),
                shell.layout.pane_order().len(),
            )
        });
        assert_eq!(state, (true, true, 1));
    }

    #[gpui::test]
    async fn ui_001_mod_b_and_mod_l_toggle_sidebars(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(crate::views::keys::bindings()));
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Shell::new_in)))
            .await
            .expect("test window");
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let shell = window.root(&mut visual).expect("shell root");
        let focus = shell.read_with(&visual, |shell, cx| shell.focus_handle(cx));
        visual
            .update_window(window.into(), |_, window, cx| {
                window.focus(&focus, cx);
            })
            .expect("focus shell");
        let platform = crate::model::keymap::Platform::current();
        for key in ["B", "L"] {
            let chord = crate::model::keymap::Chord::parse(&format!("Mod+{key}"), platform)
                .expect("default chord");
            let keystroke = crate::model::keymap::to_gpui_keystroke_string(&chord);
            visual.simulate_keystrokes(&keystroke);
        }
        let shell = window.root(&mut visual).expect("shell root");
        let visibility = shell.read_with(&visual, |shell, _| {
            (shell.left_sidebar_visible(), shell.right_sidebar_visible())
        });
        assert_eq!(visibility, (false, false));
    }

    #[test]
    fn ui_003_drag_tab_to_right_edge_creates_split() {
        let mut layout = Layout::new("pane-a");
        let first = Tab {
            id: "tab-a".into(),
            title: "A".into(),
            kind: TabKind::Placeholder,
        };
        let second = Tab {
            id: "tab-b".into(),
            title: "B".into(),
            kind: TabKind::Placeholder,
        };
        assert!(layout.open_tab("pane-a", first));
        assert!(layout.open_tab("pane-a", second));
        assert_eq!(
            layout.move_tab_to_edge("tab-b", "pane-a", SplitDirection::Right, "pane-b"),
            Some("pane-b".into())
        );
        assert_eq!(layout.pane_order(), vec!["pane-a", "pane-b"]);
        assert_eq!(layout.panes["pane-a"].tabs.len(), 1);
        assert_eq!(layout.panes["pane-b"].tabs.len(), 1);
    }
}
