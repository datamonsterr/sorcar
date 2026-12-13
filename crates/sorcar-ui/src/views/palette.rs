//! Command palette and quick-open overlay views.
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Render,
    Subscription, Window, div, prelude::*, px, rgb,
};
use sorcar_ui_kit::{
    Dialog, ListRow, TextInput, TextInputEvent,
    theme::{Appearance, Palette, ThemeMode, resolve},
};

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
    query: String,
    rows: Vec<PaletteRow>,
    selected: usize,
    input: Entity<TextInput>,
    _input_subscription: Subscription,
    theme: Palette,
}

impl EventEmitter<PaletteEvent> for PaletteOverlay {}

impl PaletteOverlay {
    /// Creates an empty overlay with a GPUI focus handle.
    pub fn new(theme: Palette, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("palette-query", cx).with_prefix("> ");
            input.set_palette(theme.clone(), cx);
            input
        });
        let subscription =
            cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed(text) => this.apply_query(text.clone(), cx),
                TextInputEvent::Submit(_) => cx.emit(PaletteEvent::Submit(this.selected)),
                TextInputEvent::Dismiss => cx.emit(PaletteEvent::Dismiss),
            });
        Self {
            title: String::new(),
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            input,
            _input_subscription: subscription,
            theme,
        }
    }

    pub(super) fn set_palette(&mut self, theme: Palette, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_palette(theme.clone(), cx));
        self.theme = theme;
        cx.notify();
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
        self.input
            .update(cx, |input, cx| input.reset("", placeholder, cx));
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
        let query = query.into();
        self.input.update(cx, |input, cx| input.set_text(query, cx));
        self.apply_query(self.input.read(cx).text().to_owned(), cx);
    }

    fn apply_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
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
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for PaletteOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let mut container = Dialog::render("palette-overlay", theme)
            .key_context("Palette")
            .on_key_down(cx.listener(Self::on_key_down))
            .absolute()
            .top(px(56.0))
            .left(px(240.0))
            .w(px(560.0))
            .p_3()
            .gap_1()
            .child(
                div()
                    .text_color(rgb(theme.muted_text))
                    .child(self.title.clone()),
            )
            .child(self.input.clone());

        for (index, row) in self.rows.iter().take(12).enumerate() {
            let selected = index == self.selected;
            let mut item = ListRow::render(format!("palette-row-{index}"), selected, theme)
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = index;
                    cx.emit(PaletteEvent::Submit(index));
                }))
                .child(row.label.clone());
            if let Some(detail) = &row.detail {
                item = item.child(
                    div()
                        .text_color(rgb(theme.muted_text))
                        .child(detail.clone()),
                );
            }
            container = container.child(item);
        }

        container
    }
}

/// Renders a static command palette surface for a query.
pub fn palette(query: &str, rows: &[String]) -> AnyElement {
    let theme = resolve(ThemeMode::Dark, Appearance::Dark);
    let mut box_view = Dialog::render("static-palette", &theme)
        .absolute()
        .top(px(80.0))
        .left(px(280.0))
        .w(px(600.0))
        .p_3()
        .child(format!("> {query}"));
    for row in rows {
        box_view = box_view.child(div().py_1().child(row.clone()));
    }
    box_view.into_any_element()
}
