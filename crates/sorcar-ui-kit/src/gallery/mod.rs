//! Renderable component fixtures and the desktop gallery.

mod fixtures;
mod foundations;
mod navigation;
mod sections;

pub use fixtures::{FIXTURES, Fixture};

use gpui::{
    Context, Entity, Focusable, KeyDownEvent, Render, Window, WindowAppearance, div, prelude::*,
    px, rgb,
};

use crate::{
    ComponentSize, TextInput,
    theme::{Appearance, Density, Palette, ThemeMetrics, ThemeMode, resolve},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Picker,
    Menu,
    Details,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceTab {
    Terminal,
    Chat,
    Changes,
}

impl WorkspaceTab {
    const ALL: [Self; 3] = [Self::Terminal, Self::Chat, Self::Changes];

    const fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Chat => "Chat",
            Self::Changes => "Changes",
        }
    }
}

/// A scrollable gallery with live appearance, density, and component previews.
pub struct ComponentGallery {
    mode: ThemeMode,
    density: Density,
    inputs: Option<(Palette, [Entity<TextInput>; 3])>,
    expanded: bool,
    tab: WorkspaceTab,
    file_open: bool,
    file_active: bool,
    selected: WorkspaceTab,
    overlay: Option<Overlay>,
    last_action: Option<&'static str>,
}

impl ComponentGallery {
    /// Creates the gallery with the specified initial preview.
    pub fn new(mode: ThemeMode) -> Self {
        Self {
            mode,
            density: Density::Default,
            inputs: None,
            expanded: false,
            tab: WorkspaceTab::Terminal,
            file_open: true,
            file_active: false,
            selected: WorkspaceTab::Terminal,
            overlay: None,
            last_action: None,
        }
    }

    fn control_size(&self) -> ComponentSize {
        match self.density {
            Density::Compact => ComponentSize::Xs,
            Density::Default => ComponentSize::Sm,
            Density::Comfortable => ComponentSize::Md,
        }
    }

    fn toggle_overlay(&mut self, overlay: Overlay, cx: &mut Context<Self>) {
        self.overlay = (self.overlay != Some(overlay)).then_some(overlay);
        cx.notify();
    }

    fn record_action(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.overlay = None;
        self.last_action = Some(message);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key == "escape" && self.overlay.take().is_some() {
            cx.notify();
            cx.stop_propagation();
        } else if stroke.key == "p"
            && (stroke.modifiers.control || stroke.modifiers.platform)
            && let Some((_, [_, search, _])) = &self.inputs
        {
            window.focus(&search.read(cx).focus_handle(cx), cx);
            cx.stop_propagation();
        }
    }

    fn prepare_inputs(
        &mut self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> [Entity<TextInput>; 3] {
        use crate::Icon;
        let (previous, inputs) = self.inputs.get_or_insert_with(|| {
            (
                palette.clone(),
                [
                    fixtures::input(
                        "gallery-input-xs",
                        Icon::Folder,
                        ComponentSize::Xs,
                        "Filter workspaces",
                        palette,
                        cx,
                    ),
                    fixtures::input(
                        fixtures::TEXT_INPUT.selector,
                        Icon::Search,
                        ComponentSize::Sm,
                        "Find in workspace",
                        palette,
                        cx,
                    ),
                    fixtures::input(
                        "gallery-input-md",
                        Icon::GitBranch,
                        ComponentSize::Md,
                        "Branch name",
                        palette,
                        cx,
                    ),
                ],
            )
        });
        if previous != palette {
            *previous = palette.clone();
            for input in &*inputs {
                input.update(cx, |input, cx| input.set_palette(palette.clone(), cx));
            }
        }
        inputs.clone()
    }
}

impl Render for ComponentGallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
        };
        let palette = resolve(self.mode, appearance);
        let metrics = ThemeMetrics::for_density(self.density);
        let inputs = self.prepare_inputs(&palette, cx);
        let body = div()
            .flex()
            .flex_col()
            .mx_auto()
            .w_full()
            .max_w(px(1100.))
            .p(metrics.spacing.xl)
            .gap(metrics.spacing.xl)
            .child(self.controls(&palette, &metrics, inputs, cx))
            .child(self.navigation(&palette, &metrics, cx))
            .child(sections::feedback(&palette, &metrics, cx))
            .child(foundations::render(&palette, &metrics));

        div()
            .id("component-gallery")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.text))
            .font_family(palette.font_ui())
            .text_size(metrics.type_scale.md)
            .on_key_down(cx.listener(Self::key_down))
            .child(self.toolbar(&palette, &metrics, cx))
            .child(
                div()
                    .id("gallery-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
}

#[cfg(test)]
#[path = "../tests/gallery.rs"]
mod tests;
