//! Terminal surface abstraction and pane slot.
use sorcar_ui_kit::theme::{Appearance, Palette, SyntaxColor, ThemeMode, resolve};
use std::any::Any;
use std::path::PathBuf;
use std::time::Duration;

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, AsyncApp, Bounds, ClipboardItem, Context, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, Task,
    WeakEntity, Window, div, prelude::*, px, rgb,
};
use sorcar_terminal::emulator::GridSnapshot;
use sorcar_terminal::input::{self, InputMode, Key, Modifiers};

use crate::model::terminal::{CellPos, SavedTerminal, Selection};
use crate::views::terminal_grid::{CellMetrics, FONT_SIZE, LINE_HEIGHT, cell_at, themed_grid};
use crate::views::terminal_ptyd::PtydSurface;

/// UI-facing terminal process adapter.
pub trait TerminalSurface: Any + Send + 'static {
    /// Returns the terminal title.
    fn title(&self) -> String;
    /// Writes encoded input bytes.
    fn write_input(&mut self, bytes: &[u8]);
    /// Resizes the terminal grid.
    fn resize(&mut self, cols: u16, rows: u16);
    /// Reports whether the underlying process is alive.
    fn is_alive(&self) -> bool;
    /// Returns a terminal connection or command error when one is available.
    fn error(&self) -> Option<String> {
        None
    }
    /// Returns currently visible terminal lines.
    fn visible_lines(&self) -> Vec<String>;
    /// Styled grid of the visible screen, when the surface has one.
    fn grid(&self) -> Option<GridSnapshot> {
        None
    }
    /// Scrollback plus visible lines, oldest first (used to persist for restore).
    fn history_lines(&self) -> Vec<String> {
        self.visible_lines()
    }
    /// Last known working directory, if any.
    fn cwd(&self) -> Option<PathBuf> {
        None
    }
}

/// In-memory terminal surface used before a PTY factory is installed and in tests.
#[derive(Default)]
pub struct RecordingSurface {
    written: Vec<u8>,
    lines: Vec<String>,
    alive: bool,
    grid: Option<GridSnapshot>,
    cwd: Option<PathBuf>,
}
impl RecordingSurface {
    /// Creates a live empty recording surface.
    pub fn new() -> Self {
        Self {
            written: Vec::new(),
            lines: Vec::new(),
            alive: true,
            grid: None,
            cwd: None,
        }
    }
    /// Replaces the visible plain lines.
    pub fn set_lines(&mut self, lines: Vec<String>) {
        self.lines = lines;
    }
    /// Sets the styled grid returned by [`TerminalSurface::grid`].
    pub fn set_grid(&mut self, grid: GridSnapshot) {
        self.grid = Some(grid);
    }
    /// Sets the reported working directory.
    pub fn set_cwd(&mut self, cwd: impl Into<PathBuf>) {
        self.cwd = Some(cwd.into());
    }
    /// Returns all bytes written to this surface.
    pub fn written(&self) -> &[u8] {
        &self.written
    }
}
impl TerminalSurface for RecordingSurface {
    fn title(&self) -> String {
        "Terminal".into()
    }
    fn write_input(&mut self, bytes: &[u8]) {
        self.written.extend_from_slice(bytes);
    }
    fn resize(&mut self, _cols: u16, _rows: u16) {}
    fn is_alive(&self) -> bool {
        self.alive
    }
    fn visible_lines(&self) -> Vec<String> {
        self.lines.clone()
    }
    fn grid(&self) -> Option<GridSnapshot> {
        self.grid.clone()
    }
    fn cwd(&self) -> Option<PathBuf> {
        self.cwd.clone()
    }
}

/// Converts a GPUI keystroke to terminal bytes using sorcar-terminal's shared encoder.
pub fn keystroke_to_terminal_bytes(
    keystroke: &gpui::Keystroke,
    mode: InputMode,
) -> Option<Vec<u8>> {
    let key = match keystroke.key.to_ascii_lowercase().as_str() {
        "enter" | "return" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "c" if keystroke.modifiers.control => Key::CtrlC,
        "u" if keystroke.modifiers.control => Key::CtrlU,
        "d" if keystroke.modifiers.control => return Some(vec![4]),
        "b" if keystroke.modifiers.alt => return Some(b"\x1bb".to_vec()),
        _ => return None,
    };
    Some(input::encode_key(
        key,
        Modifiers {
            shift: keystroke.modifiers.shift,
            ctrl: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
        },
        mode,
    ))
}

/// Callback that persists a terminal's restorable state.
type PersistSink = Box<dyn Fn(&SavedTerminal)>;
const PERSIST_INTERVAL: Duration = Duration::from_secs(2);

/// Focusable terminal pane that forwards key input to a terminal surface and repaints on output.
pub struct TerminalPane {
    surface: Box<dyn TerminalSurface>,
    focus_handle: FocusHandle,
    _poll_task: Option<Task<()>>,
    restored: Option<SavedTerminal>,
    persist: Option<PersistSink>,
    last_persist: Option<Instant>,
    selection: Option<Selection>,
    selecting: bool,
    grid_bounds: Rc<StdCell<Bounds<Pixels>>>,
    metrics: CellMetrics,
    cell_width_override: Option<Pixels>,
}
impl TerminalPane {
    /// Creates a terminal pane using GPUI's view context.
    pub fn new(surface: Box<dyn TerminalSurface>, cx: &mut Context<Self>) -> Self {
        let poll_task = (&*surface as &dyn Any)
            .downcast_ref::<PtydSurface>()
            .map(|ptyd| {
                let session = ptyd.session().clone();
                cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    let mut last_version = session.change_version();
                    let mut dirty = false;
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                        let current = session.change_version();
                        let changed = current != last_version;
                        last_version = current;
                        dirty |= changed;
                        if (changed || dirty)
                            && this
                                .update(cx, |pane, cx| {
                                    if changed {
                                        cx.notify();
                                    }
                                    if dirty && pane.try_persist(false) {
                                        dirty = false;
                                    }
                                })
                                .is_err()
                        {
                            break;
                        }
                        if !changed && !dirty && this.upgrade().is_none() {
                            break;
                        }
                    }
                })
            });
        Self {
            surface,
            focus_handle: cx.focus_handle(),
            _poll_task: poll_task,
            restored: None,
            persist: None,
            last_persist: None,
            selection: None,
            selecting: false,
            grid_bounds: Rc::new(StdCell::new(Bounds::default())),
            metrics: CellMetrics {
                width: px(FONT_SIZE * 0.6),
                height: px(LINE_HEIGHT),
            },
            cell_width_override: None,
        }
    }
    /// Returns the underlying terminal surface.
    pub fn surface(&self) -> &dyn TerminalSurface {
        self.surface.as_ref()
    }
    /// Returns a mutable reference to the underlying terminal surface.
    pub fn surface_mut(&mut self) -> &mut dyn TerminalSurface {
        self.surface.as_mut()
    }
    /// Returns the current terminal title from the surface.
    pub fn title(&self) -> String {
        self.surface.title()
    }
    /// Shows saved scrollback read-only above the live terminal (TERM-010).
    pub fn set_restored(&mut self, saved: SavedTerminal) {
        self.restored = Some(saved);
    }
    /// Returns the read-only restored scrollback, if any.
    pub fn restored(&self) -> Option<&SavedTerminal> {
        self.restored.as_ref()
    }
    /// Installs the callback that persists this terminal's cwd and scrollback.
    pub fn set_persist_sink(&mut self, sink: impl Fn(&SavedTerminal) + 'static) {
        self.persist = Some(Box::new(sink));
    }
    /// Stops persisting (the tab was closed on purpose).
    pub fn discard_persistence(&mut self) {
        self.persist = None;
    }
    /// Overrides the measured cell width (deterministic layout in tests).
    pub fn set_cell_width(&mut self, width: Pixels) {
        self.cell_width_override = Some(width);
    }
    /// Returns the cell size used by the last render.
    pub fn cell_metrics(&self) -> CellMetrics {
        self.metrics
    }
    /// Restored scrollback followed by the live scrollback, bounded, plus the last known cwd.
    pub fn capture(&self) -> SavedTerminal {
        let mut lines = self
            .restored
            .as_ref()
            .map(|saved| saved.lines.clone())
            .unwrap_or_default();
        lines.extend(self.surface.history_lines());
        let cwd = self
            .surface
            .cwd()
            .map(|cwd| cwd.to_string_lossy().into_owned())
            .or_else(|| self.restored.as_ref().map(|saved| saved.cwd.clone()))
            .unwrap_or_default();
        SavedTerminal::capture(cwd, lines)
    }
    /// Persists now, or only when the throttle interval passed. Returns whether it is up to date.
    pub fn try_persist(&mut self, force: bool) -> bool {
        let Some(sink) = &self.persist else {
            return true;
        };
        if !force
            && self
                .last_persist
                .is_some_and(|at| at.elapsed() < PERSIST_INTERVAL)
        {
            return false;
        }
        sink(&self.capture());
        self.last_persist = Some(Instant::now());
        true
    }
    /// Returns the current selection.
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }
    /// Returns the selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        Some(selection.text(&self.surface.grid()?))
    }
    /// Copies the selection to the clipboard. Returns whether anything was copied.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        match self.selected_text() {
            Some(text) if !text.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                true
            }
            _ => false,
        }
    }
    fn cell_for(&self, position: gpui::Point<Pixels>) -> Option<CellPos> {
        let grid = self.surface.grid()?;
        Some(cell_at(
            position,
            self.grid_bounds.get().origin,
            self.metrics,
            &grid,
        ))
    }
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.selecting = true;
        self.selection = self.cell_for(event.position).map(Selection::new);
        cx.notify();
    }
    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting
            && event.pressed_button == Some(MouseButton::Left)
            && let Some(cell) = self.cell_for(event.position)
            && let Some(selection) = &mut self.selection
        {
            selection.head = cell;
            cx.notify();
        }
    }
    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        if let Some(cell) = self.cell_for(event.position)
            && let Some(selection) = &mut self.selection
        {
            selection.head = cell;
            if selection.anchor == selection.head {
                self.selection = None;
            }
        }
        cx.notify();
    }
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let is_copy = key.key.eq_ignore_ascii_case("c")
            && (key.modifiers.platform || (key.modifiers.control && key.modifiers.shift));
        if is_copy {
            self.copy_selection(cx);
            cx.stop_propagation();
        } else if let Some(bytes) = keystroke_to_terminal_bytes(key, InputMode::Standard) {
            self.surface.write_input(&bytes);
            cx.stop_propagation();
            cx.notify();
        } else if key.modifiers.control || key.modifiers.alt {
            cx.stop_propagation();
        } else if !key.modifiers.platform
            && let Some(text) = &key.key_char
        {
            self.surface.write_input(text.as_bytes());
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn measure_cell_width(&self, window: &Window) -> Pixels {
        self.cell_width_override.unwrap_or_else(|| {
            let system = window.text_system();
            let id = system.resolve_font(&gpui::font("monospace"));
            system
                .advance(id, px(FONT_SIZE), 'm')
                .map(|size| size.width)
                .unwrap_or(px(FONT_SIZE * 0.6))
        })
    }
}
impl Drop for TerminalPane {
    fn drop(&mut self) {
        self.try_persist(true);
    }
}
impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::current(window, cx);
        self.metrics = CellMetrics {
            width: self.measure_cell_width(window),
            height: px(LINE_HEIGHT),
        };
        let mut body = div()
            .id("terminal-pane")
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .p_3()
            .overflow_y_scroll()
            .bg(rgb(theme.terminal_background()))
            .text_color(rgb(theme.text))
            .font_family("monospace");
        if let Some(error) = self.surface.error() {
            body = body.child(div().text_color(rgb(theme.removed)).child(error));
        }
        if let Some(saved) = self.restored.as_ref().filter(|s| !s.lines.is_empty()) {
            let mut restored = div()
                .id("terminal-restored")
                .flex()
                .flex_col()
                .text_color(rgb(theme.muted_text));
            for line in &saved.lines {
                restored = restored.child(div().h(px(LINE_HEIGHT)).child(line.clone()));
            }
            body = body.child(restored).child(
                div()
                    .id("terminal-restored-divider")
                    .my_1()
                    .text_color(rgb(theme.syntax(SyntaxColor::Comment)))
                    .child("── restored (read-only) ──"),
            );
        }
        if let Some(grid) = self.surface.grid() {
            let sink = Rc::clone(&self.grid_bounds);
            let element = themed_grid(&grid, self.metrics, self.selection, sink, &theme);
            body = body.child(
                div()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .child(element),
            );
            return body;
        }
        let lines = self.surface.visible_lines();
        if lines.is_empty() {
            body = body.child("Terminal starting…");
        } else {
            for line in lines {
                body = body.child(line);
            }
        }
        body
    }
}

/// Renders an unconnected terminal surface placeholder.
pub fn terminal_placeholder(surface: &dyn TerminalSurface) -> AnyElement {
    let theme = resolve(ThemeMode::Dark, Appearance::Dark);
    let lines = surface.visible_lines();
    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .p_3()
        .bg(rgb(theme.terminal_background()))
        .text_color(rgb(theme.text))
        .font_family("monospace");
    if lines.is_empty() {
        body = body.child("Terminal starting…");
    } else {
        for line in lines {
            body = body.child(line);
        }
    }
    body.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, Modifiers as GpuiModifiers};

    fn key(key: &str, control: bool, alt: bool, shift: bool) -> Keystroke {
        Keystroke {
            key: key.into(),
            key_char: None,
            modifiers: GpuiModifiers {
                control,
                alt,
                shift,
                ..Default::default()
            },
        }
    }

    #[test]
    fn ui_008_terminal_keys_pass_through() {
        let checks = [
            (key("c", true, false, false), b"\x03".to_vec()),
            (key("d", true, false, false), b"\x04".to_vec()),
            (key("b", false, true, false), b"\x1bb".to_vec()),
            (key("up", false, false, false), b"\x1b[A".to_vec()),
            (key("down", false, false, false), b"\x1b[B".to_vec()),
            (key("left", false, false, false), b"\x1b[D".to_vec()),
            (key("right", false, false, false), b"\x1b[C".to_vec()),
        ];
        for (stroke, expected) in checks {
            assert_eq!(
                keystroke_to_terminal_bytes(&stroke, InputMode::Standard),
                Some(expected)
            );
        }
    }

    #[test]
    fn ui_008_shift_enter_sends_newline_sequence() {
        assert_eq!(
            keystroke_to_terminal_bytes(&key("enter", false, false, true), InputMode::Standard),
            Some(b"\x1b[200~\r\x1b[201~".to_vec())
        );
    }
}
