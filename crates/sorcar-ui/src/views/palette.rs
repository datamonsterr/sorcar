//! Command palette and quick-open overlay views.
use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, Pixels, Point, Render, UTF16Selection, Window, div,
    prelude::*, px, rgb,
};

use crate::model::shell::theme::Palette;

/// One display row inside [`PaletteOverlay`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteRow {
    /// Primary display label.
    pub label: String,
    /// Optional trailing metadata (keybinding chord or directory path).
    pub detail: Option<String>,
}

/// Events emitted by [`PaletteOverlay`] to the owning shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// Query text changed.
    QueryChanged(String),
    /// User confirmed the currently selected row (or typed query).
    Submit(usize),
    /// User dismissed the overlay with Escape.
    Dismiss,
}

/// Focusable command-palette / quick-open overlay supporting keyboard navigation and IME text input.
pub struct PaletteOverlay {
    title: String,
    placeholder: String,
    query: String,
    rows: Vec<PaletteRow>,
    selected: usize,
    focus_handle: FocusHandle,
    theme: Palette,
}

impl EventEmitter<PaletteEvent> for PaletteOverlay {}

impl PaletteOverlay {
    /// Creates an empty overlay with a GPUI focus handle.
    pub fn new(theme: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            title: String::new(),
            placeholder: String::new(),
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            focus_handle: cx.focus_handle(),
            theme,
        }
    }

    /// Configures header, placeholder, and clears the current query.
    pub fn reset(
        &mut self,
        title: impl Into<String>,
        placeholder: impl Into<String>,
        rows: Vec<PaletteRow>,
        cx: &mut Context<Self>,
    ) {
        self.title = title.into();
        self.placeholder = placeholder.into();
        self.query.clear();
        self.rows = rows;
        self.selected = 0;
        cx.notify();
    }

    /// Replaces displayed rows after a query update.
    pub fn set_rows(&mut self, rows: Vec<PaletteRow>, cx: &mut Context<Self>) {
        self.rows = rows;
        if self.selected >= self.rows.len() {
            self.selected = 0;
        }
        cx.notify();
    }

    /// Sets the query programmatically and notifies listeners.
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.query = query.into();
        self.selected = 0;
        cx.emit(PaletteEvent::QueryChanged(self.query.clone()));
        cx.notify();
    }

    /// Returns the current query string.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Returns the currently selected row index.
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// Returns the rendered rows.
    pub fn rows(&self) -> &[PaletteRow] {
        &self.rows
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.to_ascii_lowercase();
        match key.as_str() {
            "enter" | "return" => {
                cx.emit(PaletteEvent::Submit(self.selected));
                cx.stop_propagation();
            }
            "escape" => {
                cx.emit(PaletteEvent::Dismiss);
                cx.stop_propagation();
            }
            "backspace" => {
                if self.query.pop().is_some() {
                    self.selected = 0;
                    cx.emit(PaletteEvent::QueryChanged(self.query.clone()));
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "down" | "arrowdown" => {
                if !self.rows.is_empty() {
                    self.selected = (self.selected + 1) % self.rows.len();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "up" | "arrowup" => {
                if !self.rows.is_empty() {
                    self.selected = if self.selected == 0 {
                        self.rows.len() - 1
                    } else {
                        self.selected - 1
                    };
                    cx.notify();
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Focusable for PaletteOverlay {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for PaletteOverlay {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = range.start.min(self.query.len());
        let end = range.end.min(self.query.len());
        actual.replace(start..end);
        Some(self.query[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.query.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        _range: Range<usize>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.query.encode_utf16().count())
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.query.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleaned = text.replace(['\r', '\n'], "");
        let range = range.unwrap_or(self.query.len()..self.query.len());
        let start = range.start.min(self.query.len());
        let end = range.end.min(self.query.len());
        self.query.replace_range(start..end, &cleaned);
        self.selected = 0;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(PaletteEvent::QueryChanged(self.query.clone()));
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _new_selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, window, cx);
    }
}

impl Render for PaletteOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let query_display = if self.query.is_empty() {
            format!("> {}", self.placeholder)
        } else {
            format!("> {}", self.query)
        };
        let mut container = div()
            .id("palette-overlay")
            .debug_selector(|| "palette-overlay".to_owned())
            .key_context("Palette")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .absolute()
            .top(px(56.0))
            .left(px(240.0))
            .w(px(560.0))
            .p_3()
            .bg(rgb(theme.panel))
            .border_1()
            .border_color(rgb(theme.border))
            .text_color(rgb(theme.text))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(rgb(theme.muted_text))
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .bg(rgb(theme.bg))
                    .border_1()
                    .border_color(rgb(theme.accent))
                    .child(query_display),
            );

        for (index, row) in self.rows.iter().take(12).enumerate() {
            let selected = index == self.selected;
            let mut item = div()
                .id(("palette-row", index))
                .debug_selector(move || format!("palette-row-{index}"))
                .flex()
                .justify_between()
                .px_2()
                .py_1()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = index;
                    cx.emit(PaletteEvent::Submit(index));
                }))
                .child(row.label.clone());
            if selected {
                item = item.bg(rgb(theme.selection));
            }
            if let Some(detail) = &row.detail {
                item = item.child(
                    div()
                        .text_color(rgb(theme.muted_text))
                        .child(detail.clone()),
                );
            }
            container = container.child(item);
        }

        let focus = self.focus_handle.clone();
        let entity = cx.entity();
        container.child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                },
            )
            .h(px(1.0)),
        )
    }
}

/// Renders a static command palette surface for a query.
pub fn palette(query: &str, rows: &[String]) -> AnyElement {
    let mut box_view = div()
        .absolute()
        .top(px(80.0))
        .left(px(280.0))
        .w(px(600.0))
        .p_3()
        .bg(rgb(0x2d2d30))
        .text_color(rgb(0xffffff))
        .child(format!("> {query}"));
    for row in rows {
        box_view = box_view.child(div().py_1().child(row.clone()));
    }
    box_view.into_any_element()
}
