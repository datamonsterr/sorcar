use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    Context, Focusable, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, Window, div,
    prelude::*,
};

use crate::gallery::{ComponentGallery, FIXTURES};
use crate::theme::{Appearance, ThemeMode, resolve};
use crate::{Button, ButtonStyle, TextInput, TextInputEvent};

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
