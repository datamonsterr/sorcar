use gpui::{Context, Div, Role, Stateful, div, prelude::*, px, relative, rgb};

use super::fixtures::*;
use super::sections::{panel, sample_label, section};
use super::{ComponentGallery, Overlay, WorkspaceTab};
use crate::{
    Badge, BadgeTone, Button, ButtonStyle, Card, Collapsible, ComponentSize, DropdownMenu, Icon,
    IconButton, IconButtonStyle, IconSize, ListRow, Popover, Select, TabItem, TabStrip, Tabs,
    TabsStyle,
    components::identified,
    theme::{Palette, ThemeMetrics},
};

impl ComponentGallery {
    pub(super) fn navigation(
        &self,
        p: &Palette,
        metrics: &ThemeMetrics,
        cx: &mut Context<Self>,
    ) -> Div {
        section("Navigation and disclosure", metrics).child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.md)
                .child(self.tabs_and_rows(p, metrics, cx))
                .child(self.overlays(p, metrics, cx)),
        )
    }

    fn tabs_and_rows(
        &self,
        p: &Palette,
        metrics: &ThemeMetrics,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel("gallery-tabs-panel", "Tabs and rows", p, metrics)
            .flex_1()
            .min_w(px(330.))
            .child(
                Tabs::render(TABS.selector, TabsStyle::Segmented, p)
                    .self_start()
                    .aria_label("Workspace views")
                    .children(
                        WorkspaceTab::ALL
                            .map(|tab| self.tab_item(tab, TabsStyle::Segmented, p, cx)),
                    ),
            )
            .child(
                Tabs::render("gallery-underline-tabs", TabsStyle::Underline, p)
                    .aria_label("Workspace views with underline")
                    .children(
                        WorkspaceTab::ALL
                            .map(|tab| self.tab_item(tab, TabsStyle::Underline, p, cx)),
                    ),
            )
            .child(self.file_strip(p, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics.spacing.xxs)
                    .child(SECTION_HEADER.render(p, cx))
                    .child(
                        ListRow::render(LIST_ROW.selector, true, p)
                            .min_h(metrics.row_height)
                            .child(Icon::FolderOpen.render(IconSize::Sm, rgb(p.accent).into()))
                            .child(div().flex_1().child("sorcar-ui-kit"))
                            .child(Badge::tone(
                                "gallery-active-workspace",
                                "Active",
                                BadgeTone::Accent,
                                p,
                            )),
                    )
                    .child(
                        ListRow::render("gallery-idle-row", false, p)
                            .min_h(metrics.row_height)
                            .child(Icon::Folder.render(IconSize::Sm, rgb(p.muted_text).into()))
                            .child("docs"),
                    ),
            )
            .child(self.disclosure(p, cx))
    }

    fn tab_item(
        &self,
        tab: WorkspaceTab,
        style: TabsStyle,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, icon) = match tab {
            WorkspaceTab::Terminal => ("terminal", Icon::Terminal),
            WorkspaceTab::Chat => ("chat", Icon::Chat),
            WorkspaceTab::Changes => ("changes", Icon::GitDiff),
        };
        let group = if style == TabsStyle::Segmented {
            "segmented"
        } else {
            "underline"
        };
        TabItem::styled(
            format!("gallery-{group}-{id}"),
            tab.label(),
            Some(icon),
            self.tab == tab,
            false,
            style,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.tab = tab;
            cx.notify();
        }))
    }

    fn file_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        TabStrip::render(TAB_STRIP.selector, p)
            .py_1()
            .child(
                TabItem::with_meta(
                    "gallery-strip-terminal",
                    "Terminal",
                    Some(Icon::Terminal),
                    !self.file_active,
                    false,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.file_active = false;
                    cx.notify();
                })),
            )
            .when(self.file_open, |strip| {
                strip.child(
                    TabItem::with_meta(
                        TAB_ITEM.selector,
                        "README.md",
                        Some(Icon::File),
                        self.file_active,
                        true,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_active = true;
                        cx.notify();
                    }))
                    .child(
                        TabItem::close_button("gallery-strip-close", p).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.file_open = false;
                                this.file_active = false;
                                cx.stop_propagation();
                                cx.notify();
                            },
                        )),
                    ),
                )
            })
            .when(!self.file_open, |strip| {
                strip.child(
                    IconButton::sized(
                        "gallery-strip-add",
                        Icon::Plus,
                        "Reopen README.md",
                        IconButtonStyle::Ghost,
                        ComponentSize::Xs,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_open = true;
                        this.file_active = true;
                        cx.notify();
                    })),
                )
            })
    }

    fn disclosure(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        Collapsible::surface(COLLAPSIBLE.selector, p)
            .child(
                Collapsible::header(
                    "gallery-disclosure",
                    "Read workspace files",
                    Some(Icon::Terminal),
                    Some("2 results".into()),
                    self.expanded,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.expanded = !this.expanded;
                    cx.notify();
                })),
            )
            .when(self.expanded, |disclosure| {
                disclosure.child(
                    Collapsible::body(p).child(
                        identified("gallery-disclosure-body")
                            .font_family(p.font_mono())
                            .child("README.md\ncrates/sorcar-ui-kit/src/lib.rs"),
                    ),
                )
            })
    }

    fn overlays(
        &self,
        p: &Palette,
        metrics: &ThemeMetrics,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel("gallery-overlay-panel", "Picker and overlays", p, metrics)
            .flex_1()
            .min_w(px(340.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(metrics.spacing.sm)
                    .child(self.picker(p, cx))
                    .child(self.dropdown(p, cx))
                    .child(self.popover(p, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(metrics.spacing.sm)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(155.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(sample_label("Dropdown menu", p))
                            .child(Self::menu(DROPDOWN_MENU.selector, p, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(134.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(sample_label("Popover", p))
                            .child(POPOVER.render(p, cx)),
                    ),
            )
    }

    fn picker(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let open = self.overlay == Some(Overlay::Picker);
        let trigger = Select::render(SELECT.selector, self.selected.label(), open, p)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_overlay(Overlay::Picker, cx)));
        div().relative().child(trigger).when(open, |slot| {
            let options = Popover::render("gallery-picker-popup", p)
                .role(Role::ListBox)
                .aria_label("Workspace view")
                .min_w(px(126.))
                .p_1()
                .children(WorkspaceTab::ALL.map(|tab| {
                    Select::option(
                        format!("gallery-option-{}", tab.label()),
                        tab.label(),
                        self.selected == tab,
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = tab;
                        this.overlay = None;
                        cx.notify();
                    }))
                }));
            slot.child(popup_slot().child(Popover::defer(options)))
        })
    }

    fn dropdown(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let open = self.overlay == Some(Overlay::Menu);
        let trigger = IconButton::render(
            "gallery-menu-trigger",
            Icon::MoreHorizontal,
            "Workspace actions",
            IconButtonStyle::Secondary,
            p,
        )
        .aria_expanded(open)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_overlay(Overlay::Menu, cx)));
        div().relative().child(trigger).when(open, |slot| {
            slot.child(popup_slot().child(Popover::defer(Self::menu("gallery-menu-popup", p, cx))))
        })
    }

    fn menu(id: &'static str, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        DropdownMenu::render(id, p)
            .child(
                DropdownMenu::item(
                    format!("{id}-rename"),
                    "Rename",
                    Some(Icon::Pencil),
                    Some("F2".into()),
                    false,
                    false,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.record_action("Rename selected.", cx))),
            )
            .child(DropdownMenu::item(
                format!("{id}-share"),
                "Share",
                Some(Icon::ExternalLink),
                None,
                false,
                true,
                p,
            ))
            .child(DropdownMenu::separator(format!("{id}-separator"), p))
            .child(
                DropdownMenu::item(
                    format!("{id}-remove"),
                    "Remove",
                    Some(Icon::Trash),
                    None,
                    true,
                    false,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.record_action("Remove selected.", cx))),
            )
    }

    fn popover(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let open = self.overlay == Some(Overlay::Details);
        let trigger = Button::with_icon(
            "gallery-popover-trigger",
            Icon::AlertCircle,
            "Details",
            ButtonStyle::Outline,
            ComponentSize::Sm,
            p,
        )
        .aria_expanded(open)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_overlay(Overlay::Details, cx)));
        div().relative().child(trigger).when(open, |slot| {
            slot.child(
                popup_slot().child(Popover::anchored(
                    "gallery-popover-popup",
                    p,
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w(px(156.))
                        .child(Card::header("Workspace details", "main · Local machine", p))
                        .child(
                            Button::sized(
                                "gallery-popover-done",
                                "Done",
                                ButtonStyle::Secondary,
                                ComponentSize::Xs,
                                p,
                            )
                            .self_end()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_overlay(Overlay::Details, cx)
                            })),
                        ),
                )),
            )
        })
    }
}

fn popup_slot() -> Div {
    div().absolute().left_0().top(relative(1.)).mt_1()
}
