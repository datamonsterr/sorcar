use gpui::{Div, FontWeight, div, prelude::*, px, rgb};

use super::sections::{panel, sample_label, section};
use crate::{
    Icon, IconSize,
    components::identified,
    theme::{Palette, ThemeMetrics},
};

pub(super) fn render(p: &Palette, metrics: &ThemeMetrics) -> Div {
    section("Foundations", metrics)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.md)
                .child(colors(p, metrics))
                .child(typography(p, metrics)),
        )
        .child(icons(p, metrics))
}

fn colors(p: &Palette, metrics: &ThemeMetrics) -> impl IntoElement {
    let tokens = [
        ("Canvas", p.bg),
        ("Panel", p.panel),
        ("Elevated", p.elevated),
        ("Popover", p.popover),
        ("Input", p.input_bg),
        ("Border", p.border),
        ("Strong border", p.border_strong),
        ("Floating border", p.border_floating),
        ("Focus", p.border_focus),
        ("Text", p.text),
        ("Secondary text", p.secondary_text),
        ("Muted text", p.muted_text),
        ("Primary", p.primary),
        ("Accent", p.accent),
        ("Hover", p.hover),
        ("Active", p.active),
        ("Selection", p.selection),
        ("Success", p.success),
        ("Warning", p.warning),
        ("Danger", p.destructive),
        ("Info", p.info),
        ("Working", p.working()),
        ("Success tint", p.success_surface),
        ("Warning tint", p.warning_surface),
        ("Danger tint", p.destructive_surface),
        ("Info tint", p.info_surface),
        ("Tooltip", p.tooltip_bg),
        ("Tooltip text", p.tooltip_fg),
    ];
    panel("gallery-palette", "Palette tokens", p, metrics)
        .flex_grow(1.)
        .flex_basis(px(540.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics.spacing.sm)
                .children(tokens.map(|(name, color)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .w(px(88.))
                        .child(
                            div()
                                .h(px(18.))
                                .w_full()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(p.border_strong))
                                .bg(rgb(color)),
                        )
                        .child(sample_label(name, p))
                        .child(
                            div()
                                .font_family(p.font_mono())
                                .child(sample_label(format!("#{color:06X}"), p)),
                        )
                })),
        )
}

fn typography(p: &Palette, metrics: &ThemeMetrics) -> impl IntoElement {
    let scale = metrics.type_scale;
    let samples = [
        ("XL · 18", "Pane title", scale.xl),
        ("LG · 15", "Section heading", scale.lg),
        ("MD · 13", "Body text", scale.md),
        ("SM · 12", "Control label", scale.sm),
        ("XS · 11", "Caption and metadata", scale.xs),
    ];
    panel("gallery-typography", "Geist", p, metrics)
        .flex_grow(1.)
        .flex_basis(px(235.))
        .children(samples.map(|(name, sample, size)| {
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .child(div().w(px(44.)).flex_none().child(sample_label(name, p)))
                .child(
                    div()
                        .text_size(size)
                        .font_weight(FontWeight::MEDIUM)
                        .child(sample),
                )
        }))
}

fn icons(p: &Palette, metrics: &ThemeMetrics) -> impl IntoElement {
    panel("gallery-icons", "Icons", p, metrics).child(
        div()
            .flex()
            .flex_wrap()
            .gap(metrics.spacing.sm)
            .children(Icon::ALL.iter().map(|&icon| {
                identified(format!("gallery-icon-{}", icon.name()))
                    .w(px(108.))
                    .py(metrics.spacing.sm)
                    .px_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(p.border))
                    .bg(rgb(p.panel))
                    .child(icon.render(IconSize::Md, rgb(p.text).into()))
                    .child(sample_label(icon.name(), p))
            })),
    )
}
