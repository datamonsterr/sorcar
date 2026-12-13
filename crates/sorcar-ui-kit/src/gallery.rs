//! Renderable component fixtures and the desktop gallery.

use gpui::{AnyElement, App, Context, Render, Window, div, prelude::*, rgb};

use crate::theme::{Appearance, Palette, ThemeMode, resolve};
use crate::{Badge, Button, ButtonStyle, Dialog, ListRow, TabStrip, TextInput, ToastView};

/// A component example with a stable root debug selector.
pub struct Fixture {
    /// Public type the fixture renders.
    pub component: &'static str,
    /// Selector of the component's root element.
    pub selector: &'static str,
    render: fn(&'static str, &Palette, &mut App) -> AnyElement,
}

impl Fixture {
    /// Renders the component with the requested palette.
    pub fn render(&self, palette: &Palette, cx: &mut App) -> AnyElement {
        (self.render)(self.selector, palette, cx)
    }
}

/// All public components, with representative states for the gallery.
pub static FIXTURES: &[Fixture] = &[
    Fixture {
        component: "Button",
        selector: "fixture-button",
        render: |id, theme, _| {
            Button::render(id, "Continue", ButtonStyle::Accent, theme)
                .on_click(|_, _, _| {})
                .into_any_element()
        },
    },
    Fixture {
        component: "ListRow",
        selector: "fixture-list-row",
        render: |id, theme, _| {
            ListRow::render(id, true, theme)
                .child("Selected workspace")
                .into_any_element()
        },
    },
    Fixture {
        component: "TabStrip",
        selector: "fixture-tab-strip",
        render: |id, theme, _| {
            TabStrip::render(id, theme)
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .border_b_2()
                        .border_color(rgb(theme.accent))
                        .child("Terminal"),
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .text_color(rgb(theme.muted_text))
                        .child("README.md"),
                )
                .into_any_element()
        },
    },
    Fixture {
        component: "Dialog",
        selector: "fixture-dialog",
        render: |id, theme, _| {
            Dialog::render(id, theme)
                .p_3()
                .gap_2()
                .child("Create workspace")
                .child(
                    div()
                        .text_color(rgb(theme.muted_text))
                        .child("Enter a name for the new branch."),
                )
                .into_any_element()
        },
    },
    Fixture {
        component: "TextInput",
        selector: "fixture-text-input",
        render: |id, theme, cx| {
            cx.new(|cx| {
                let mut input = TextInput::new(id, cx);
                input.set_palette(theme.clone(), cx);
                input.reset("", "Workspace name", cx);
                input
            })
            .into_any_element()
        },
    },
    Fixture {
        component: "Badge",
        selector: "fixture-badge",
        render: |id, theme, _| Badge::render(id, "Needs review", true, theme).into_any_element(),
    },
    Fixture {
        component: "ToastView",
        selector: "fixture-toast",
        render: |id, theme, _| {
            ToastView::render(id, "Could not save README.md", true, theme).into_any_element()
        },
    },
];

/// A gallery of the live components with a light/dark preview control.
pub struct ComponentGallery {
    mode: ThemeMode,
}

impl ComponentGallery {
    /// Creates the gallery with the specified initial preview.
    pub fn new(mode: ThemeMode) -> Self {
        Self { mode }
    }
}

impl Render for ComponentGallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = resolve(self.mode, Appearance::Dark);
        let choices = [(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")];
        let switches = choices.map(|(mode, label)| {
            let style = if self.mode == mode {
                ButtonStyle::Accent
            } else {
                ButtonStyle::Secondary
            };
            Button::render(label, label, style, &theme).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.mode = mode;
                    cx.notify();
                },
            ))
        });
        let mut gallery = div()
            .id("component-gallery")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p_4()
            .gap_4()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.text))
            .child(div().flex().gap_2().children(switches));
        for fixture in FIXTURES {
            gallery = gallery.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_color(rgb(theme.muted_text))
                            .child(fixture.component),
                    )
                    .child(fixture.render(&theme, cx)),
            );
        }
        gallery
    }
}
