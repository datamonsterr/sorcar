use gpui::{Hsla, TestAppContext, rgb};
use sorcar_ui_kit::theme::{Appearance, ThemeMode, resolve};

use super::Shell;

#[gpui::test]
fn qual_020_light_shell_paints_palette_backgrounds(cx: &mut TestAppContext) {
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    visual.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.open_command_palette(Some(window), cx));
    });
    visual.run_until_parked();

    visual.update(|_, cx| cx.set_global(ThemeMode::Light));
    visual.run_until_parked();

    let light = resolve(ThemeMode::Light, Appearance::Dark);
    for (selector, expected) in [
        ("status-bar", light.status_background()),
        ("left-sidebar", light.panel),
        ("right-sidebar", light.panel),
        ("palette-overlay", light.popover),
        ("pane-pane-1", light.bg),
    ] {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} missing"));
        let painted = visual.update(|window, _| {
            let bounds = bounds.scale(window.scale_factor());
            window.painted_quads().into_iter().any(|quad| {
                quad.bounds == bounds
                    && quad.background.as_solid() == Some(Hsla::from(rgb(expected)))
            })
        });
        assert!(painted, "{selector} did not paint {expected:#x}");
    }
}
