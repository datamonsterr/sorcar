//! Terminal surface abstraction and pane slot.
use std::any::Any;
use std::time::Duration;

use gpui::{
    AnyElement, AsyncApp, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Task,
    WeakEntity, Window, div, prelude::*, rgb,
};
use sorcar_terminal::input::{self, InputMode, Key, Modifiers};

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
    /// Returns currently visible terminal lines.
    fn visible_lines(&self) -> Vec<String>;
}

/// In-memory terminal surface used before a PTY factory is installed and in tests.
#[derive(Default)]
pub struct RecordingSurface {
    written: Vec<u8>,
    lines: Vec<String>,
    alive: bool,
}
impl RecordingSurface {
    /// Creates a live empty recording surface.
    pub fn new() -> Self {
        Self {
            written: Vec::new(),
            lines: Vec::new(),
            alive: true,
        }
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

/// Focusable terminal pane that forwards key input to a terminal surface and repaints on output.
pub struct TerminalPane {
    surface: Box<dyn TerminalSurface>,
    focus_handle: FocusHandle,
    _poll_task: Option<Task<()>>,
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
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                        let current = session.change_version();
                        if current != last_version {
                            last_version = current;
                            if this.update(cx, |_, cx| cx.notify()).is_err() {
                                break;
                            }
                        } else if this.upgrade().is_none() {
                            break;
                        }
                    }
                })
            });
        Self {
            surface,
            focus_handle: cx.focus_handle(),
            _poll_task: poll_task,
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
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bytes) = keystroke_to_terminal_bytes(&event.keystroke, InputMode::Standard) {
            self.surface.write_input(&bytes);
            cx.stop_propagation();
            cx.notify();
        } else if event.keystroke.modifiers.control || event.keystroke.modifiers.alt {
            cx.stop_propagation();
        } else if !event.keystroke.modifiers.platform
            && let Some(text) = &event.keystroke.key_char
        {
            self.surface.write_input(text.as_bytes());
            cx.stop_propagation();
            cx.notify();
        }
    }
}
impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
impl Render for TerminalPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .bg(rgb(0x111111))
            .text_color(rgb(0xd4d4d4))
            .font_family("monospace");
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
    let lines = surface.visible_lines();
    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .p_3()
        .bg(rgb(0x111111))
        .text_color(rgb(0xd4d4d4))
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
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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
