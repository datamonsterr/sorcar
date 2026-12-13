use gpui::{
    App, Context, Div, Entity, Focusable, FontWeight, Role, Stateful, div, prelude::*, px, rgb,
};

use super::{ComponentGallery, fixtures::*};
use crate::{
    Badge, BadgeTone, Button, ButtonStyle, Card, ComponentSize, Divider, Icon, IconButton,
    IconButtonStyle, StatusDot, StatusTone, TabItem, Tabs, TabsStyle, TextInput, ToastTone,
    ToastView,
    theme::{Density, Palette, ThemeMetrics, ThemeMode},
};

impl ComponentGallery {
    pub(super) fn toolbar(
        &self,
        p: &Palette,
        metrics: &ThemeMetrics,
        cx: &mut Context<Self>,
    ) -> Div {
        let light = p.is_light();
        let appearance = [
            (ThemeMode::Light, "Light", Icon::Sun, light),
            (ThemeMode::Dark, "Dark", Icon::Moon, !light),
        ];
        let themes = Tabs::render("gallery-theme", TabsStyle::Segmented, p)
            .aria_label("Appearance")
            .children(appearance.map(|(mode, name, icon, active)| {
                TabItem::with_meta(name, name, Some(icon), active, false, p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.mode = mode;
                        cx.notify();
                    },
                ))
            }));
        let sizes = [
            (Density::Compact, "Compact"),
            (Density::Default, "Default"),
            (Density::Comfortable, "Comfortable"),
        ];
        let densities = Tabs::render("gallery-density", TabsStyle::Segmented, p)
            .aria_label("Density")
            .children(sizes.map(|(density, name)| {
                TabItem::render(name, name, self.density == density, p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.density = density;
                        cx.notify();
                    },
                ))
            }));
        div()
            .flex_none()
            .bg(rgb(p.panel))
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .w_full()
                    .max_w(px(1100.))
                    .mx_auto()
                    .px(metrics.spacing.xl)
                    .py(metrics.spacing.md)
                    .gap(metrics.spacing.sm)
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("UI Kit Gallery"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(metrics.spacing.md)
                            .child(themes)
                            .child(Divider::vertical("gallery-toolbar-divider", p))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(sample_label("Density", p))
                                    .child(densities),
                            ),
                    ),
            )
    }

    pub(super) fn controls(
        &self,
        p: &Palette,
        metrics: &ThemeMetrics,
        [filter, search, branch]: [Entity<TextInput>; 3],
        cx: &mut Context<Self>,
    ) -> Div {
        let size = self.control_size();
        section("Controls", metrics).child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.md)
                .child(
                    panel("gallery-button-panel", "Buttons", p, metrics)
                        .flex_grow(1.)
                        .flex_basis(px(590.))
                        .child(button_showcase(size, p, metrics, cx))
                        .child(DIVIDER.render(p, cx))
                        .child(icon_showcase(size, search.clone(), p, metrics, cx))
                        .when_some(self.last_action, |panel, message| {
                            panel.child(
                                div()
                                    .id("gallery-last-action")
                                    .role(Role::Status)
                                    .child(sample_label(message, p)),
                            )
                        }),
                )
                .child(
                    panel("gallery-input-panel", "Text inputs", p, metrics)
                        .flex_grow(1.)
                        .flex_basis(px(282.))
                        .children([("XS", filter), ("SM", search), ("MD", branch)].map(
                            |(label, input)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(metrics.spacing.sm)
                                    .child(
                                        div().w(px(20.)).flex_none().child(sample_label(label, p)),
                                    )
                                    .child(div().flex_1().min_w_0().child(input))
                            },
                        )),
                ),
        )
    }
}

fn button_showcase(
    size: ComponentSize,
    p: &Palette,
    metrics: &ThemeMetrics,
    cx: &mut Context<ComponentGallery>,
) -> Div {
    let primary = Button::with_icon(
        BUTTON.selector,
        Icon::Plus,
        "Create workspace",
        ButtonStyle::Primary,
        size,
        p,
    )
    .on_click(cx.listener(|this, _, _, cx| this.record_action("Create workspace selected.", cx)));
    let buttons = [
        ("Secondary", ButtonStyle::Secondary),
        ("Accent", ButtonStyle::Accent),
        ("Ghost", ButtonStyle::Ghost),
        ("Outline", ButtonStyle::Outline),
        ("Delete", ButtonStyle::Destructive),
        ("Disabled", ButtonStyle::Disabled),
    ];
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(metrics.spacing.sm)
        .child(primary)
        .children(buttons.map(|(label, style)| {
            Button::sized(format!("button-{label}"), label, style, size, p).when(
                style != ButtonStyle::Disabled,
                |button| {
                    button
                        .on_click(cx.listener(move |this, _, _, cx| this.record_action(label, cx)))
                },
            )
        }))
}

fn icon_showcase(
    size: ComponentSize,
    search: Entity<TextInput>,
    p: &Palette,
    metrics: &ThemeMetrics,
    cx: &mut Context<ComponentGallery>,
) -> Div {
    let icons = [
        (
            "gallery-refresh",
            "Refresh",
            Icon::Refresh,
            IconButtonStyle::Secondary,
            ComponentSize::Xs,
        ),
        (
            "gallery-add",
            "Add workspace",
            Icon::Plus,
            IconButtonStyle::Accent,
            ComponentSize::Md,
        ),
        (
            "gallery-trash",
            "Delete",
            Icon::Trash,
            IconButtonStyle::Destructive,
            ComponentSize::Sm,
        ),
        (
            "gallery-unavailable",
            "Unavailable",
            Icon::Settings,
            IconButtonStyle::Disabled,
            ComponentSize::Sm,
        ),
    ];
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(metrics.spacing.sm)
        .child(
            IconButton::with_shortcut(
                ICON_BUTTON.selector,
                Icon::Search,
                "Find files",
                "Ctrl+P",
                IconButtonStyle::Ghost,
                size,
                p,
            )
            .on_click(move |_, window, app| window.focus(&search.read(app).focus_handle(app), app)),
        )
        .children(icons.map(|(id, label, icon, style, size)| {
            IconButton::sized(id, icon, label, style, size, p).when(
                style != IconButtonStyle::Disabled,
                |button| {
                    button
                        .on_click(cx.listener(move |this, _, _, cx| this.record_action(label, cx)))
                },
            )
        }))
        .child(TOOLTIP.render(p, cx))
}

pub(super) fn feedback(p: &Palette, metrics: &ThemeMetrics, cx: &mut App) -> Div {
    section("Surfaces and feedback", metrics)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.md)
                .child(status(p, metrics, cx))
                .child(notifications(p, metrics, cx)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.md)
                .child(
                    panel("gallery-cards-panel", "Cards", p, metrics)
                        .flex_1()
                        .min_w(px(252.))
                        .child(CARD.render(p, cx))
                        .child(
                            Card::compact("gallery-compact-card", p)
                                .bg(rgb(p.bg))
                                .child(Card::header(
                                    "Remote machine",
                                    "Connect to a shared development host.",
                                    p,
                                )),
                        ),
                )
                .child(
                    panel("gallery-empty-panel", "Empty state", p, metrics)
                        .flex_1()
                        .min_w(px(240.))
                        .child(EMPTY_STATE.render(p, cx)),
                )
                .child(
                    panel("gallery-dialog-panel", "Dialog preview", p, metrics)
                        .flex_1()
                        .min_w(px(265.))
                        .child(DIALOG.render(p, cx)),
                ),
        )
}

fn status(p: &Palette, metrics: &ThemeMetrics, cx: &mut App) -> Stateful<Div> {
    let badges = [
        ("Accent", BadgeTone::Accent),
        ("Success", BadgeTone::Success),
        ("Warning", BadgeTone::Warning),
        ("Destructive", BadgeTone::Destructive),
        ("Outline", BadgeTone::Outline),
    ];
    let statuses = [
        ("Working", StatusTone::Working),
        ("Success", StatusTone::Success),
        ("Warning", StatusTone::Warning),
        ("Error", StatusTone::Error),
        ("Unread", StatusTone::Unread),
    ];
    panel("gallery-status-panel", "Badges and status dots", p, metrics)
        .flex_1()
        .min_w(px(325.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.sm)
                .child(BADGE.render(p, cx))
                .children(
                    badges.map(|(name, tone)| Badge::tone(format!("badge-{name}"), name, tone, p)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.sm)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(STATUS_DOT.render(p, cx))
                        .child(sample_label("Idle", p)),
                )
                .children(statuses.map(|(name, tone)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(StatusDot::render(format!("status-{name}"), tone, p))
                        .child(sample_label(name, p))
                })),
        )
}

fn notifications(p: &Palette, metrics: &ThemeMetrics, cx: &mut App) -> Stateful<Div> {
    panel("gallery-toast-panel", "Notifications", p, metrics)
        .flex_1()
        .min_w(px(295.))
        .child(TOAST.render(p, cx))
        .child(ToastView::tone(
            "gallery-toast-success",
            "Workspace is ready.",
            ToastTone::Success,
            p,
        ))
        .child(ToastView::tone(
            "gallery-toast-warning",
            "Branch has uncommitted changes.",
            ToastTone::Warning,
            p,
        ))
        .child(ToastView::tone(
            "gallery-toast-error",
            "Could not save README.md.",
            ToastTone::Error,
            p,
        ))
}

pub(super) fn section(title: &'static str, metrics: &ThemeMetrics) -> Div {
    div().flex().flex_col().gap(metrics.spacing.sm).child(
        div()
            .text_size(metrics.type_scale.xl)
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    )
}

pub(super) fn panel(
    id: &'static str,
    title: &'static str,
    p: &Palette,
    metrics: &ThemeMetrics,
) -> Stateful<Div> {
    Card::render(id, p)
        .bg(rgb(p.elevated))
        .p(metrics.spacing.lg)
        .gap(metrics.spacing.md)
        .child(
            div()
                .text_size(metrics.type_scale.md)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

pub(super) fn sample_label(label: impl Into<gpui::SharedString>, p: &Palette) -> Div {
    div()
        .text_size(px(11.))
        .text_color(rgb(p.muted_text))
        .child(label.into())
}
