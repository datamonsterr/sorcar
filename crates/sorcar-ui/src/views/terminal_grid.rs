//! Styled-grid rendering for the terminal pane: one positioned element per style span.

use std::cell::Cell as StdCell;
use std::rc::Rc;

use gpui::{AnyElement, Bounds, FontWeight, Hsla, Pixels, canvas, div, prelude::*, px, rgb};
use sorcar_terminal::emulator::GridSnapshot;

use crate::model::terminal::{CellPos, Selection, Span, styled_rows_with_palette};

use sorcar_ui_kit::theme::{Appearance, Palette, ThemeMode, resolve};

/// Terminal font size in pixels.
pub const FONT_SIZE: f32 = 13.0;
/// Height of one terminal row in pixels.
pub const LINE_HEIGHT: f32 = 18.0;

/// Pixel size of one terminal cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// Width of one column.
    pub width: Pixels,
    /// Height of one row.
    pub height: Pixels,
}

/// Maps a window position to the grid cell under it, clamped to the grid.
pub fn cell_at(
    position: gpui::Point<Pixels>,
    origin: gpui::Point<Pixels>,
    metrics: CellMetrics,
    snapshot: &GridSnapshot,
) -> CellPos {
    let axis = |pos: Pixels, origin: Pixels, size: Pixels, count: usize| {
        let cell = ((pos - origin) / size).floor().max(0.0) as usize;
        cell.min(count.saturating_sub(1))
    };
    CellPos {
        col: axis(position.x, origin.x, metrics.width, snapshot.cols),
        row: axis(position.y, origin.y, metrics.height, snapshot.rows),
    }
}

fn span_element(row: usize, index: usize, span: &Span, metrics: CellMetrics) -> AnyElement {
    let mut element = div()
        .absolute()
        .left(metrics.width * span.start_col as f32)
        .top(px(0.0))
        .w(metrics.width * span.width_cols as f32)
        .h(metrics.height)
        .overflow_hidden()
        .whitespace_nowrap()
        .font_family("monospace")
        .text_size(px(FONT_SIZE))
        .text_color(rgb(span.fg))
        .debug_selector(|| format!("terminal-span-{row}-{index}"));
    if let Some(bg) = span.bg {
        element = element.bg(rgb(bg));
    }
    if span.bold {
        element = element.font_weight(FontWeight::BOLD);
    }
    if span.italic {
        element = element.italic();
    }
    if span.underline {
        element = element.underline();
    }
    element.child(span.text.clone()).into_any_element()
}

/// Renders the grid; `bounds_sink` receives the grid's laid-out bounds for mouse mapping.
pub fn render_grid(
    snapshot: &GridSnapshot,
    metrics: CellMetrics,
    selection: Option<Selection>,
    bounds_sink: Rc<StdCell<Bounds<Pixels>>>,
) -> AnyElement {
    let theme = resolve(ThemeMode::Dark, Appearance::Dark);
    themed_grid(snapshot, metrics, selection, bounds_sink, &theme)
}

pub(super) fn themed_grid(
    snapshot: &GridSnapshot,
    metrics: CellMetrics,
    selection: Option<Selection>,
    bounds_sink: Rc<StdCell<Bounds<Pixels>>>,
    theme: &Palette,
) -> AnyElement {
    let mut terminal = theme.terminal;
    terminal[17] = theme.terminal_background();
    let rows = styled_rows_with_palette(snapshot, &terminal);
    let mut grid = div()
        .id("terminal-grid")
        .relative()
        .flex_none()
        .w(metrics.width * snapshot.cols as f32)
        .h(metrics.height * snapshot.rows as f32)
        .debug_selector(|| "terminal-grid".to_owned())
        .child(
            canvas(move |bounds, _, _| bounds_sink.set(bounds), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
    if let Some(selection) = selection {
        let (start, end) = selection.normalised();
        for row in start.row..=end.row.min(snapshot.rows.saturating_sub(1)) {
            let from = if row == start.row { start.col } else { 0 };
            let to = if row == end.row {
                end.col
            } else {
                snapshot.cols.saturating_sub(1)
            };
            grid = grid.child(
                div()
                    .absolute()
                    .left(metrics.width * from as f32)
                    .top(metrics.height * row as f32)
                    .w(metrics.width * (to + 1).saturating_sub(from) as f32)
                    .h(metrics.height)
                    .bg(Hsla::from(rgb(theme.selection)).opacity(0.4)),
            );
        }
    }
    for (row, spans) in rows.iter().enumerate() {
        let mut row_el = div()
            .absolute()
            .left(px(0.0))
            .top(metrics.height * row as f32)
            .w_full()
            .h(metrics.height);
        for (index, span) in spans.iter().enumerate() {
            row_el = row_el.child(span_element(row, index, span, metrics));
        }
        grid = grid.child(row_el);
    }
    grid.into_any_element()
}
