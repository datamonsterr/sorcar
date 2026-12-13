use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{
    Context, Focusable, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, Window, div,
    point, prelude::*, px, size,
};

use crate::theme::{Appearance, ThemeMode, resolve};
use crate::{
    Badge, BadgeTone, ComponentSize, Icon, IconButton, IconButtonStyle, IconSize, TextInput,
    ToastTone, ToastView,
};

struct IconActions(Rc<Cell<usize>>);

impl Render for IconActions {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = resolve(ThemeMode::Dark, Appearance::Dark);
        let enabled_count = Rc::clone(&self.0);
        let disabled_count = Rc::clone(&self.0);
        div()
            .flex()
            .gap_2()
            .p_5()
            .child(
                IconButton::with_shortcut(
                    "icon-action",
                    Icon::Plus,
                    "Create workspace",
                    "Ctrl+N",
                    IconButtonStyle::Accent,
                    ComponentSize::Xs,
                    &p,
                )
                .on_click(move |_, _, _| enabled_count.set(enabled_count.get() + 1)),
            )
            .child(
                IconButton::sized(
                    "disabled-icon-action",
                    Icon::Trash,
                    "Unavailable",
                    IconButtonStyle::Disabled,
                    ComponentSize::Md,
                    &p,
                )
                .on_click(move |_, _, _| disabled_count.set(disabled_count.get() + 1)),
            )
    }
}

#[gpui::test]
fn icon_button_shows_live_tooltip_and_activates_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    let clock = cx.executor();
    let count = Rc::new(Cell::new(0));
    let (_, visual) = cx.add_window_view(|_, _| IconActions(Rc::clone(&count)));
    let enabled = visual.debug_bounds("icon-action").expect("enabled button");
    let disabled = visual
        .debug_bounds("disabled-icon-action")
        .expect("disabled button");
    assert_eq!(enabled.size, size(px(22.), px(22.)));
    assert_eq!(disabled.size, size(px(32.), px(32.)));

    assert!(visual.debug_bounds("icon-action-tooltip").is_none());
    visual.simulate_mouse_move(enabled.center(), None, Modifiers::default());
    clock.advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    let tip = visual
        .debug_bounds("icon-action-tooltip")
        .expect("visible tooltip");
    assert!(tip.size.width > enabled.size.width);
    visual.simulate_mouse_move(point(px(200.), px(200.)), None, Modifiers::default());
    clock.advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    assert!(visual.debug_bounds("icon-action-tooltip").is_none());

    visual.simulate_click(disabled.center(), Modifiers::default());
    assert_eq!(count.get(), 0);
    visual.simulate_click(enabled.center(), Modifiers::default());
    assert_eq!(count.get(), 1);
    visual.run_until_parked();
    visual.simulate_keystrokes("enter");
    visual.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("enter key"),
    });
    assert_eq!(count.get(), 2);
}

struct Tones(ThemeMode);

impl Render for Tones {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = resolve(self.0, Appearance::Dark);
        let badges = [
            ("neutral", BadgeTone::Neutral),
            ("accent", BadgeTone::Accent),
            ("success", BadgeTone::Success),
            ("warning", BadgeTone::Warning),
            ("destructive", BadgeTone::Destructive),
            ("outline", BadgeTone::Outline),
        ];
        let toasts = [
            ("info-toast", ToastTone::Info),
            ("success-toast", ToastTone::Success),
            ("warning-toast", ToastTone::Warning),
            ("error-toast", ToastTone::Error),
        ];
        div()
            .flex()
            .flex_col()
            .items_start()
            .children(badges.map(|(id, tone)| Badge::tone(id, "Workspace", tone, &p)))
            .children(toasts.map(|(id, tone)| ToastView::tone(id, "Workspace updated", tone, &p)))
    }
}

#[gpui::test]
fn badge_and_toast_tones_render_consistent_geometry_in_both_palettes(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let (_, visual) = cx.add_window_view(|_, _| Tones(mode));
        let badge = visual.debug_bounds("neutral").expect("neutral badge").size;
        let toast = visual.debug_bounds("info-toast").expect("info toast").size;
        assert!(toast.height > badge.height);
        for selector in ["accent", "success", "warning", "destructive", "outline"] {
            assert_eq!(
                visual.debug_bounds(selector).map(|bounds| bounds.size),
                Some(badge)
            );
        }
        for selector in ["success-toast", "warning-toast", "error-toast"] {
            assert_eq!(
                visual.debug_bounds(selector).map(|bounds| bounds.size),
                Some(toast)
            );
        }
    }
}

#[gpui::test]
fn text_input_icon_and_prefix_stay_outside_the_editable_text(cx: &mut TestAppContext) {
    let (input, visual) = cx.add_window_view(|_, cx| {
        TextInput::new("icon-input", cx)
            .with_icon(Icon::Search)
            .with_prefix("Find:")
            .with_size(ComponentSize::Md)
    });
    visual.update(|window, cx| window.focus(&input.read(cx).focus_handle(cx), cx));
    visual.run_until_parked();
    let bounds = visual.debug_bounds("icon-input").expect("input");
    assert_eq!(bounds.size.height, ComponentSize::Md.height());
    let icon = visual
        .debug_bounds("icon-input-icon")
        .expect("leading icon");
    assert_eq!(icon.size, size(IconSize::Md.px(), IconSize::Md.px()));
    visual.simulate_input("README");
    input.read_with(visual, |input, _| assert_eq!(input.text(), "README"));
}
