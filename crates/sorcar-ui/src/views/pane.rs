//! Pane tree rendering and tab drag-and-drop overlays.
use gpui::{
    AnyElement, Context, Half, Hsla, IntoElement, Pixels, Point, Render, Window, div, prelude::*,
    px, rgb,
};

use crate::model::layout::{LayoutNode, SplitAxis, SplitDirection, TabId, TabKind};
use crate::views::shell::Shell;
use sorcar_ui_kit::{TabStrip, theme::Palette};

/// Drag payload carried while dragging a tab onto a tab bar or pane edge drop zone.
#[derive(Clone, Debug)]
pub struct TabDrag {
    /// Stable identifier of the dragged tab.
    pub tab_id: TabId,
    /// Label rendered inside the floating drag preview.
    pub title: String,
    position: Point<Pixels>,
}

impl TabDrag {
    /// Creates a drag payload for a tab.
    pub fn new(tab_id: TabId, title: String) -> Self {
        Self {
            tab_id,
            title,
            position: Point::default(),
        }
    }

    fn with_position(&self, position: Point<Pixels>) -> Self {
        Self {
            tab_id: self.tab_id.clone(),
            title: self.title.clone(),
            position,
        }
    }
}

impl Render for TabDrag {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::current(window, cx);
        let width = px(140.0);
        let height = px(28.0);
        div()
            .pl(self.position.x - width.half())
            .pt(self.position.y - height.half())
            .child(
                div()
                    .w(width)
                    .h(height)
                    .px_2()
                    .flex()
                    .items_center()
                    .bg(Hsla::from(rgb(theme.selection)).opacity(0.8))
                    .border_1()
                    .border_color(rgb(theme.accent))
                    .text_color(rgb(theme.text))
                    .child(self.title.clone()),
            )
    }
}

/// Renders the shell's recursive pane tree with draggable tabs and edge drop zones.
pub(crate) fn render_pane_tree(
    shell: &mut Shell,
    node: &LayoutNode,
    theme: &Palette,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    match node {
        LayoutNode::Leaf(pane_id) => render_leaf_pane(shell, pane_id, theme, window, cx),
        LayoutNode::Split { axis, children, .. } => {
            let mut container = div().flex().flex_1().min_w_0().min_h_0();
            if *axis == SplitAxis::Vertical {
                container = container.flex_col();
            }
            for child in children {
                container = container.child(render_pane_tree(shell, child, theme, window, cx));
            }
            container.into_any_element()
        }
    }
}

fn render_leaf_pane(
    shell: &mut Shell,
    pane_id: &str,
    theme: &Palette,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let focused = shell.layout.focused_pane == pane_id;
    let pane_snapshot = shell.layout.panes.get(pane_id).cloned();
    let drop_pane_id = pane_id.to_owned();
    let selector_pane = format!("pane-{pane_id}");
    let mut tab_bar = TabStrip::render(format!("tab-bar-{pane_id}"), theme)
        .h(px(34.0))
        .on_drop(cx.listener(move |this, drag: &TabDrag, _, cx| {
            this.drop_tab_on_pane(&drag.tab_id, &drop_pane_id, cx);
        }));

    tab_bar = tab_bar.child(
        div()
            .id("new-tab")
            .debug_selector(|| "new-tab".to_owned())
            .cursor_pointer()
            .px_3()
            .child("+")
            .on_click(cx.listener(|shell, _, window, cx| shell.open_tab_menu(Some(window), cx))),
    );
    tab_bar = append_tabs(shell, pane_id, theme, cx, tab_bar);

    let active_tab = pane_snapshot.as_ref().and_then(|pane| {
        pane.active_tab
            .as_ref()
            .and_then(|id| pane.tabs.iter().find(|t| &t.id == id))
            .cloned()
    });
    let content = shell.render_active_tab(active_tab.as_ref(), window, cx);

    let mut body = div()
        .id("pane")
        .debug_selector(|| "pane".to_owned())
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme.bg))
        .child(content);

    if cx.has_active_drag() {
        body = body
            .child(edge_drop_zone(pane_id, SplitDirection::Left, theme, cx))
            .child(edge_drop_zone(pane_id, SplitDirection::Right, theme, cx))
            .child(edge_drop_zone(pane_id, SplitDirection::Up, theme, cx))
            .child(edge_drop_zone(pane_id, SplitDirection::Down, theme, cx));
    }

    let focus_pane_id = pane_id.to_owned();
    div()
        .id(gpui::SharedString::from(format!("pane-el-{pane_id}")))
        .debug_selector(move || selector_pane.clone())
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme.bg))
        .border_1()
        .border_color(rgb(if focused { theme.accent } else { theme.border }))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.layout.focused_pane = focus_pane_id.clone();
                cx.notify();
            }),
        )
        .child(
            div()
                .id("tab-bar-region")
                .debug_selector(|| "tab-bar".to_owned())
                .child(tab_bar),
        )
        .child(body)
        .into_any_element()
}

fn edge_drop_zone(
    pane_id: &str,
    direction: SplitDirection,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let edge_name = match direction {
        SplitDirection::Left => "left",
        SplitDirection::Right => "right",
        SplitDirection::Up => "top",
        SplitDirection::Down => "bottom",
    };
    let selector = format!("drop-{pane_id}-{edge_name}");
    let target_pane = pane_id.to_owned();
    let mut zone = div()
        .id(gpui::SharedString::from(format!(
            "drop-el-{pane_id}-{edge_name}"
        )))
        .debug_selector(move || selector.clone())
        .absolute()
        .bg(Hsla::from(rgb(theme.accent)).opacity(0.2))
        .on_drop(cx.listener(move |this, drag: &TabDrag, _, cx| {
            this.drop_tab_on_edge(&drag.tab_id, &target_pane, direction, cx);
        }));

    zone = match direction {
        SplitDirection::Left => zone.left_0().top_0().bottom_0().w(px(64.0)),
        SplitDirection::Right => zone.right_0().top_0().bottom_0().w(px(64.0)),
        SplitDirection::Up => zone.top_0().left(px(64.0)).right(px(64.0)).h(px(48.0)),
        SplitDirection::Down => zone.bottom_0().left(px(64.0)).right(px(64.0)).h(px(48.0)),
    };
    zone.into_any_element()
}

fn append_tabs(
    shell: &mut Shell,
    pane_id: &str,
    theme: &Palette,
    cx: &mut Context<Shell>,
    mut tab_bar: gpui::Stateful<gpui::Div>,
) -> gpui::Stateful<gpui::Div> {
    if let Some(pane) = shell.layout.panes.get(pane_id).cloned() {
        for tab in &pane.tabs {
            let is_active = pane.active_tab.as_deref() == Some(tab.id.as_str());
            let title = shell.tab_display_title(tab, cx);
            let is_preview = matches!(tab.kind, TabKind::Editor { preview: true, .. });
            let click_pane = pane_id.to_owned();
            let click_tab = tab.id.clone();
            let close_tab = tab.id.clone();
            let tab_selector = format!("tab-{}", tab.id);
            let close_selector = format!("tab-close-{}", tab.id);
            let drag = TabDrag::new(tab.id.clone(), title.clone());

            let mut tab_el = div()
                .id(gpui::SharedString::from(format!("tab-el-{}", tab.id)))
                .debug_selector(move || tab_selector.clone())
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .h_full()
                .cursor_pointer()
                .border_r_1()
                .border_color(rgb(theme.border))
                .bg(rgb(if is_active { theme.bg } else { theme.panel }))
                .text_color(rgb(if is_preview {
                    theme.muted_text
                } else {
                    theme.text
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_tab(&click_pane, &click_tab, cx);
                }))
                .on_drag(drag, |payload: &TabDrag, position, _, cx| {
                    cx.new(|_| payload.with_position(position))
                })
                .child(title)
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("tab-close-el-{}", tab.id)))
                        .debug_selector(move || close_selector.clone())
                        .px_1()
                        .text_color(rgb(theme.muted_text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_tab_by_id(&close_tab, false, cx);
                        }))
                        .child("×"),
                );

            if is_active {
                tab_el = tab_el.border_b_2().border_color(rgb(theme.accent));
            }
            tab_bar = tab_bar.child(tab_el);
        }
    }

    tab_bar
}
