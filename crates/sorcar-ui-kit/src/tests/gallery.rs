use gpui::{Modifiers, TestAppContext, VisualTestContext, px, size};

use super::{ComponentGallery, Overlay, WorkspaceTab};
use crate::theme::{Density, ThemeMode};

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.run_until_parked();
}

#[gpui::test]
fn gallery_switches_appearance_and_density_without_resetting_input(cx: &mut TestAppContext) {
    let (gallery, visual) = cx.add_window_view(|_, _| ComponentGallery::new(ThemeMode::Dark));
    visual.simulate_resize(size(px(1120.), px(820.)));
    visual.run_until_parked();
    let initial = visual
        .debug_bounds("fixture-button")
        .expect("primary demo")
        .size
        .height;

    click(visual, "fixture-icon-button");
    visual.simulate_input("branch");
    click(visual, "Light");
    click(visual, "Compact");
    let compact = visual
        .debug_bounds("fixture-button")
        .expect("compact demo")
        .size
        .height;
    gallery.read_with(visual, |gallery, app| {
        assert_eq!(gallery.mode, ThemeMode::Light);
        assert_eq!(gallery.density, Density::Compact);
        let (palette, [_, input, _]) = gallery.inputs.as_ref().expect("mounted controls");
        assert!(palette.is_light());
        assert_eq!(input.read(app).text(), "branch");
    });

    click(visual, "Dark");
    click(visual, "Comfortable");
    let comfortable = visual
        .debug_bounds("fixture-button")
        .expect("comfortable demo")
        .size
        .height;
    assert_eq!((compact, initial, comfortable), (px(22.), px(28.), px(34.)));
    gallery.read_with(visual, |gallery, app| {
        assert_eq!(gallery.mode, ThemeMode::Dark);
        assert_eq!(gallery.density, Density::Comfortable);
        let (palette, [_, input, _]) = gallery.inputs.as_ref().expect("mounted controls");
        assert!(!palette.is_light());
        assert_eq!(input.read(app).text(), "branch");
    });

    click(visual, "Default");
    assert_eq!(
        visual
            .debug_bounds("fixture-button")
            .map(|bounds| bounds.size.height),
        Some(initial)
    );
}

#[gpui::test]
fn gallery_toggles_disclosure_and_selects_and_closes_tabs(cx: &mut TestAppContext) {
    let (gallery, visual) = cx.add_window_view(|_, _| ComponentGallery::new(ThemeMode::Light));
    visual.simulate_resize(size(px(1120.), px(820.)));
    visual.run_until_parked();

    assert!(visual.debug_bounds("gallery-disclosure-body").is_none());
    click(visual, "gallery-disclosure");
    assert!(visual.debug_bounds("gallery-disclosure-body").is_some());
    click(visual, "gallery-disclosure");
    assert!(visual.debug_bounds("gallery-disclosure-body").is_none());

    click(visual, "gallery-segmented-chat");
    gallery.read_with(visual, |gallery, _| {
        assert!(gallery.tab == WorkspaceTab::Chat)
    });
    click(visual, "gallery-underline-changes");
    gallery.read_with(visual, |gallery, _| {
        assert!(gallery.tab == WorkspaceTab::Changes)
    });

    assert!(visual.debug_bounds("fixture-tab-item-dirty").is_some());
    click(visual, "gallery-strip-close");
    assert!(visual.debug_bounds("fixture-tab-item").is_none());
    gallery.read_with(visual, |gallery, _| assert!(!gallery.file_active));
    click(visual, "gallery-strip-add");
    assert!(visual.debug_bounds("fixture-tab-item").is_some());
    gallery.read_with(visual, |gallery, _| assert!(gallery.file_active));
}

#[gpui::test]
fn gallery_picker_menu_and_popover_open_and_dismiss(cx: &mut TestAppContext) {
    let (gallery, visual) = cx.add_window_view(|_, _| ComponentGallery::new(ThemeMode::Dark));
    visual.simulate_resize(size(px(1120.), px(820.)));
    visual.run_until_parked();

    click(visual, "fixture-select");
    assert!(visual.debug_bounds("gallery-picker-popup").is_some());
    click(visual, "gallery-option-Chat");
    assert!(visual.debug_bounds("gallery-picker-popup").is_none());
    gallery.read_with(visual, |gallery, _| {
        assert!(gallery.selected == WorkspaceTab::Chat)
    });

    click(visual, "gallery-menu-trigger");
    let menu = visual
        .debug_bounds("gallery-menu-popup")
        .expect("anchored menu");
    let trigger = visual
        .debug_bounds("gallery-menu-trigger")
        .expect("menu trigger");
    assert!(menu.top() >= trigger.bottom());
    click(visual, "gallery-menu-popup-rename");
    assert!(visual.debug_bounds("gallery-menu-popup").is_none());
    gallery.read_with(visual, |gallery, _| {
        assert_eq!(gallery.last_action, Some("Rename selected."))
    });

    click(visual, "gallery-popover-trigger");
    assert!(visual.debug_bounds("gallery-popover-popup").is_some());
    click(visual, "gallery-popover-done");
    assert!(visual.debug_bounds("gallery-popover-popup").is_none());
    click(visual, "gallery-popover-trigger");
    gallery.read_with(visual, |gallery, _| {
        assert!(gallery.overlay == Some(Overlay::Details))
    });
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("gallery-popover-popup").is_none());
}
