//! UI-016: terminal grid layout and selection (layout-tree assertions, no pixels).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use gpui::{Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px};
use sorcar_terminal::emulator::{Emulator, GridSnapshot};

use super::terminal_slot::{RecordingSurface, TerminalPane};
use crate::model::terminal::styled_rows;

const CELL: f32 = 8.0;

fn fixture(input: &str) -> GridSnapshot {
    let mut emulator = Emulator::new(12, 3, 100);
    emulator.feed(input.as_bytes());
    emulator.snapshot()
}

fn pane(
    cx: &mut TestAppContext,
    grid: GridSnapshot,
) -> (gpui::Entity<TerminalPane>, &mut VisualTestContext) {
    let (pane, visual) = cx.add_window_view(|_, cx| {
        let mut surface = RecordingSurface::new();
        surface.set_grid(grid);
        let mut pane = TerminalPane::new(Box::new(surface), cx);
        pane.set_cell_width(px(CELL));
        pane
    });
    visual.run_until_parked();
    (pane, visual)
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no element with selector {selector}"))
}

fn near(actual: Pixels, expected: f32) {
    assert!(
        (f32::from(actual) - expected).abs() < 0.01,
        "{actual:?} != {expected}"
    );
}

#[gpui::test]
fn ui_016_grid_layout_runs_colours_and_wide_glyphs(cx: &mut TestAppContext) {
    // row 0: "ab" default, red wide glyph, green "X", green-background "gg"; row 1: bold blue "hi".
    let grid = fixture("ab\x1b[31m世\x1b[32mX\x1b[0;42mgg\x1b[0m\r\n\x1b[1;34mhi\x1b[0m");
    let rows = styled_rows(&grid);
    assert_eq!(rows[0].len(), 4, "one run per style span: {:?}", rows[0]);
    assert_eq!(rows[1].len(), 1);
    assert_eq!(rows[0][1].fg, 0xcd3131, "red foreground");
    assert_eq!(rows[0][2].fg, 0x0dbc79, "green foreground");
    assert_eq!(rows[0][3].bg, Some(0x0dbc79), "green background");
    assert_eq!(rows[0][0].bg, None);
    assert_eq!(rows[1][0].fg, 0x2472c8);
    assert!(rows[1][0].bold);

    let (_pane, visual) = pane(cx, grid);
    let grid_bounds = bounds(visual, "terminal-grid");
    let selectors: [(&'static str, usize, usize, usize); 5] = [
        ("terminal-span-0-0", 0, 0, 2),
        ("terminal-span-0-1", 0, 2, 2),
        ("terminal-span-0-2", 0, 4, 1),
        ("terminal-span-0-3", 0, 5, 2),
        ("terminal-span-1-0", 1, 0, 2),
    ];
    for (selector, row, start, width) in selectors {
        let span = bounds(visual, selector);
        near(span.origin.x - grid_bounds.origin.x, start as f32 * CELL);
        near(span.size.width, width as f32 * CELL);
        near(span.origin.y - grid_bounds.origin.y, row as f32 * 18.0);
    }
    // The wide glyph's span is exactly two cell widths.
    near(bounds(visual, "terminal-span-0-1").size.width, 2.0 * CELL);
    assert!(
        visual.debug_bounds("terminal-span-0-4").is_none(),
        "no extra runs"
    );
}

#[gpui::test]
fn ui_016_drag_two_lines_copies_text_without_padding(cx: &mut TestAppContext) {
    let (pane, visual) = pane(cx, fixture("hello\r\nwor世ld"));
    let origin = bounds(visual, "terminal-grid").origin;
    let at = |col: f32, row: f32| {
        point(
            origin.x + px(col * CELL + 1.0),
            origin.y + px(row * 18.0 + 2.0),
        )
    };
    visual.simulate_mouse_down(at(0.0, 0.0), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(at(11.0, 1.0), Some(MouseButton::Left), Modifiers::default());
    visual.simulate_mouse_up(at(11.0, 1.0), MouseButton::Left, Modifiers::default());

    let selected = pane.read_with(visual, |pane, _| pane.selected_text());
    assert_eq!(selected.as_deref(), Some("hello\nwor世ld"));

    visual.simulate_keystrokes("ctrl-shift-c");
    let copied = visual.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("hello\nwor世ld"));
}
