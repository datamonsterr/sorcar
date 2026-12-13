mod components;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AssetSource, Context, Focusable, KeyUpEvent, Keystroke, Modifiers, Render, SvgRenderer,
    TestAppContext, Window, div, prelude::*, px, rgb, size,
};

use crate::gallery::{ComponentGallery, FIXTURES};
use crate::theme::{Appearance, Density, ThemeMetrics, ThemeMode, resolve};
use crate::{Button, ButtonStyle, Icon, IconSize, TextInput, TextInputEvent, UiKitAssets};

#[test]
fn ui_014_semantic_palettes_resolve_light_and_dark() {
    let light = resolve(ThemeMode::Light, Appearance::Dark);
    let dark = resolve(ThemeMode::Dark, Appearance::Light);
    assert_eq!(resolve(ThemeMode::System, Appearance::Light), light);
    assert_eq!(resolve(ThemeMode::System, Appearance::Dark), dark);
    assert!(light.is_light());
    assert!(!dark.is_light());
    assert_eq!((light.bg, dark.bg), (0xffffff, 0x0a0a0a));
    assert_eq!((light.panel, dark.panel), (0xf5f5f5, 0x171717));
    assert_eq!((light.popover, dark.popover), (0xffffff, 0x1b1b1f));
    assert_eq!((light.border, dark.border), (0xe5e5e5, 0x26262a));
    assert_eq!((light.text, dark.text), (0x0a0a0a, 0xf0f0f0));
    assert_eq!((light.selection, dark.selection), (0xdbeafe, 0x1f3654));
    assert_eq!(light.tooltip_bg, light.text);
    assert_eq!(dark.tooltip_bg, dark.text);
    assert_ne!(light.success_surface, dark.success_surface);
    assert_ne!(light.warning_border, dark.warning_border);
    assert_ne!(light.destructive, dark.destructive);
    assert_ne!(light.info, dark.info);
    assert_ne!(light.terminal, dark.terminal);
}

#[test]
fn palette_helpers_resolve_focus_scrim_fonts_and_elevation() {
    let light = resolve(ThemeMode::Light, Appearance::Light);
    let dark = resolve(ThemeMode::Dark, Appearance::Dark);
    assert_ne!(light.focus_ring(), dark.focus_ring());
    assert!(dark.scrim().a > light.scrim().a);
    for palette in [light, dark] {
        assert_eq!(palette.focus_ring(), rgb(palette.border_focus).into());
        assert_eq!(palette.scrim().l, 0.);
        assert!((0. ..1.).contains(&palette.scrim().a));
        let small = palette.shadow_sm();
        let floating = palette.shadow_floating();
        let dialog = palette.shadow_dialog();
        assert_eq!((small.len(), floating.len(), dialog.len()), (1, 1, 2));
        assert!(small[0].blur_radius < floating[0].blur_radius);
        assert!(floating[0].blur_radius < dialog[1].blur_radius);
        assert!(small.iter().chain(&floating).chain(&dialog).all(|layer| {
            !layer.inset && layer.offset.y > px(0.) && (0. ..1.).contains(&layer.color.a)
        }));
        assert_eq!(palette.font_ui(), "Geist");
        assert_eq!(palette.font_mono(), "monospace");
    }
}

#[gpui::test]
fn theme_metrics_follow_the_density_global(cx: &mut TestAppContext) {
    let compact = ThemeMetrics::for_density(Density::Compact);
    let standard = ThemeMetrics::for_density(Density::Default);
    let comfortable = ThemeMetrics::for_density(Density::Comfortable);
    assert!(
        compact.spacing.md < standard.spacing.md && standard.spacing.md < comfortable.spacing.md
    );
    assert!(compact.control_height < standard.control_height);
    assert!(standard.control_height < comfortable.control_height);
    assert!(
        compact.row_height < standard.row_height && standard.row_height < comfortable.row_height
    );
    assert_eq!(compact.type_scale, comfortable.type_scale);
    assert_eq!(compact.radii, comfortable.radii);

    cx.update(|app| {
        assert_eq!(ThemeMetrics::current(app), standard);
        for (density, metrics) in [
            (Density::Compact, compact),
            (Density::Default, standard),
            (Density::Comfortable, comfortable),
        ] {
            app.set_global(density);
            assert_eq!(ThemeMetrics::current(app), metrics);
        }
    });
}

#[test]
fn bundled_icons_are_distinct_valid_and_loadable() -> gpui::Result<()> {
    let assets = UiKitAssets;
    let renderer = SvgRenderer::new(Arc::new(UiKitAssets));
    let listed = assets.list("icons")?;
    let mut names = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut documents = BTreeSet::new();
    let mut silhouettes = BTreeSet::new();
    assert_eq!(Icon::ALL.len(), 41);
    assert_eq!(listed.len(), Icon::ALL.len());

    for &icon in Icon::ALL {
        assert!(names.insert(icon.name()));
        assert!(paths.insert(icon.path()));
        assert_eq!(icon.path(), format!("icons/{}.svg", icon.name()));
        assert_eq!(Icon::from_path(icon.path()), Some(icon));
        assert!(!icon.bytes().is_empty(), "{icon:?}");
        assert!(documents.insert(icon.bytes()), "{icon:?}");
        assert_eq!(assets.load(icon.path())?.as_deref(), Some(icon.bytes()));
        assert!(listed.iter().any(|path| path.as_ref() == icon.path()));

        let image = renderer.render_single_frame(icon.bytes(), 1.)?;
        let pixels = image.as_bytes(0).unwrap_or_default();
        let (rgba_pixels, remainder) = pixels.as_chunks::<4>();
        assert!(remainder.is_empty(), "{icon:?}");
        let alpha: Vec<_> = rgba_pixels.iter().map(|pixel| pixel[3]).collect();
        assert!(alpha.iter().any(|&opacity| opacity > 0), "{icon:?}");
        assert!(silhouettes.insert(alpha), "{icon:?}");
    }
    assert!(assets.load("icons/missing.svg")?.is_none());
    assert!(assets.list("missing")?.is_empty());
    assert_eq!(assets.list("icons/")?, listed);
    Ok(())
}

#[test]
fn bundled_geist_font_faces_are_loadable() -> gpui::Result<()> {
    let assets = UiKitAssets;
    let paths = ["fonts/Geist-Regular.ttf", "fonts/Geist-Bold.ttf"];
    let listed = assets.list("fonts")?;
    assert_eq!(listed.len(), paths.len());
    let mut faces = BTreeSet::new();
    for path in paths {
        assert!(listed.iter().any(|entry| entry.as_ref() == path));
        let bytes = assets.load(path)?.unwrap_or_default();
        assert!(bytes.starts_with(&[0, 1, 0, 0]), "{path}");
        assert!(faces.insert(bytes));
    }
    assert!(assets.load("fonts/Geist-Italic.ttf")?.is_none());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn geist_registers_with_the_platform_text_system() -> gpui::Result<()> {
    let platform = gpui_platform::current_platform(true);
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        platform.text_system(),
    );
    cx.update(|app| {
        crate::register_fonts(app)?;
        let system = app.text_system();
        assert!(
            system
                .all_font_names()
                .iter()
                .any(|name| name == crate::UI_FONT_FAMILY)
        );
        let regular = gpui::font(crate::UI_FONT_FAMILY);
        let bold = gpui::Font {
            weight: gpui::FontWeight::BOLD,
            ..regular.clone()
        };
        assert_ne!(system.resolve_font(&regular), system.resolve_font(&bold));
        Ok(())
    })
}

struct IconView;

const SPINNING_ICON: &str = "spinning-icon";

impl Render for IconView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = resolve(ThemeMode::Dark, Appearance::Dark);
        let color = rgb(palette.text).into();
        let icon_size = IconSize::Md;
        div()
            .size_full()
            .flex()
            .flex_wrap()
            .items_start()
            .children(Icon::ALL.iter().map(|&icon| {
                icon.render(icon_size, color)
                    .debug_selector(|| icon.name().into())
            }))
            .child(
                Icon::Spinner
                    .render_spinning(icon_size, color)
                    .debug_selector(|| SPINNING_ICON.into()),
            )
    }
}

#[gpui::test]
fn all_icons_and_animated_spinner_render_in_a_window(cx: &mut TestAppContext) {
    let (_, visual) = cx.add_window_view(|_, _| IconView);
    visual.run_until_parked();
    let side = IconSize::Md.px();
    for selector in Icon::ALL
        .iter()
        .map(|icon| icon.name())
        .chain([SPINNING_ICON])
    {
        let icon_bounds = visual.debug_bounds(selector).map(|bounds| bounds.size);
        assert_eq!(icon_bounds, Some(size(side, side)), "{selector}");
    }
}

#[gpui::test]
fn qual_021_text_input_typing_select_all_delete_and_submit(cx: &mut TestAppContext) {
    let (input, visual) = cx.add_window_view(|_, cx| TextInput::new("shared-input", cx));
    let captured = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::clone(&captured);
    let _subscription = visual.update(|window, cx| {
        window.focus(&input.read(cx).focus_handle(cx), cx);
        cx.subscribe(&input, move |_, event: &TextInputEvent, _| {
            events.borrow_mut().push(event.clone());
        })
    });
    visual.run_until_parked();
    visual.simulate_input("abc");
    input.read_with(visual, |input, _| assert_eq!(input.text(), "abc"));
    visual.simulate_keystrokes("ctrl-a backspace");
    input.read_with(visual, |input, _| assert_eq!(input.text(), ""));
    visual.simulate_input("ok");
    visual.simulate_keystrokes("enter");
    input.read_with(visual, |input, _| assert_eq!(input.text(), "ok"));
    use TextInputEvent::{Changed, Submit};
    assert_eq!(
        *captured.borrow(),
        [
            Changed("a".into()),
            Changed("ab".into()),
            Changed("abc".into()),
            Changed("".into()),
            Changed("o".into()),
            Changed("ok".into()),
            Submit("ok".into()),
        ]
    );
}

struct ActionView(Rc<Cell<usize>>);

impl Render for ActionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let count = Rc::clone(&self.0);
        let palette = resolve(ThemeMode::Dark, Appearance::Dark);
        div().child(
            Button::render("shared-button", "Continue", ButtonStyle::Accent, &palette)
                .on_click(move |_, _, _| count.set(count.get() + 1)),
        )
    }
}

#[gpui::test]
fn qual_021_button_has_selector_and_activates_once_per_gesture(cx: &mut TestAppContext) {
    let count = Rc::new(Cell::new(0));
    let (_, visual) = cx.add_window_view(|_, _| ActionView(Rc::clone(&count)));
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds("shared-button")
        .expect("button selector");
    visual.simulate_click(bounds.center(), Modifiers::default());
    assert_eq!(count.get(), 1);
    visual.run_until_parked();
    visual.simulate_keystrokes("enter");
    visual.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    assert_eq!(count.get(), 2);
}

fn component_types(dir: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            names.extend(component_types(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            names.extend(source.lines().filter_map(|line| {
                let declaration = line.strip_prefix("pub struct ")?;
                let name = declaration
                    .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                    .next()?;
                Some(name.to_owned())
            }));
        }
    }
    names
}

#[test]
fn qual_022_every_component_has_a_fixture() {
    let components = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/components");
    let registered: BTreeSet<_> = FIXTURES
        .iter()
        .map(|fixture| fixture.component.to_owned())
        .collect();
    let selectors: BTreeSet<_> = FIXTURES.iter().map(|fixture| fixture.selector).collect();
    assert_eq!(registered, component_types(&components));
    assert_eq!(registered.len(), FIXTURES.len());
    assert_eq!(selectors.len(), FIXTURES.len());
}

#[gpui::test]
fn qual_022_gallery_renders_all_fixture_roots_in_light_and_dark(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let (_, visual) = cx.add_window_view(|_, _| ComponentGallery::new(mode));
        visual.run_until_parked();
        for fixture in FIXTURES {
            assert!(
                visual.debug_bounds(fixture.selector).is_some(),
                "{mode:?} {}",
                fixture.component
            );
        }
    }
}

#[gpui::test]
fn qual_021_text_input_composition_uses_utf16_offsets(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;

    let (input, visual) = cx.add_window_view(|_, cx| TextInput::new("ime-input", cx));
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.set_text("a🌱z", cx);
            input.set_selected_text_range(1..3, window, cx);
            input.replace_and_mark_text_in_range(None, "候補", Some(1..2), window, cx);
            assert_eq!(input.text(), "a候補z");
            assert_eq!(input.marked_text_range(window, cx), Some(1..3));
            assert_eq!(
                input.selected_text_range(false, window, cx).unwrap().range,
                2..3
            );
            input.replace_text_in_range(None, "🌿", window, cx);
            assert_eq!(input.text(), "a🌿z");
            assert_eq!(input.marked_text_range(window, cx), None);
            assert_eq!(
                input.selected_text_range(false, window, cx).unwrap().range,
                3..3
            );
        });
    });
}
