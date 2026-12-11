use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::vte::Perform;
use alacritty_terminal::vte::ansi::cursor_icon::CursorIcon;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
    KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, PrivateMode, Rgb,
    ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode,
};

pub(super) enum Reply {
    Bytes(Vec<u8>),
    Color(usize, Arc<dyn Fn(Rgb) -> String + Send + Sync>),
}

pub(super) struct ReplyListener(pub(super) Sender<Reply>);

impl EventListener for ReplyListener {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(text) => Reply::Bytes(text.into_bytes()),
            Event::ColorRequest(index, format) => Reply::Color(index, format),
            _ => return,
        };
        let _ = self.0.send(reply);
    }
}

pub(super) struct QueryHandler<'a> {
    pub(super) term: &'a mut Term<ReplyListener>,
    pub(super) title: &'a mut Option<String>,
    pub(super) events: &'a Receiver<Reply>,
    pub(super) replies: &'a mut Vec<Vec<u8>>,
}

impl QueryHandler<'_> {
    pub(super) fn collect_replies(&mut self) {
        self.replies
            .extend(self.events.try_iter().map(|reply| match reply {
                Reply::Bytes(bytes) => bytes,
                Reply::Color(index, format) => {
                    let color = self.term.colors()[index].unwrap_or_else(|| default_color(index));
                    format(color).into_bytes()
                }
            }));
    }
}

// Preserve the terminal's other VTE actions when overriding query handling.
macro_rules! forward {
    ($($method:ident($($arg:ident: $ty:ty),*);)+) => {
        $(fn $method(&mut self, $($arg: $ty),*) {
            self.term.$method($($arg),*);
        })+
    };
}

impl Handler for QueryHandler<'_> {
    fn dynamic_color_sequence(&mut self, prefix: String, index: usize, terminator: &str) {
        self.term.dynamic_color_sequence(prefix, index, terminator);
        // A single OSC 4 can query a palette entry and then update it.
        self.collect_replies();
    }

    fn set_title(&mut self, title: Option<String>) {
        self.title.clone_from(&title);
        self.term.set_title(title);
    }

    forward! {
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
        input(character: char);
        goto(line: i32, col: usize);
        goto_line(line: i32);
        goto_col(col: usize);
        insert_blank(count: usize);
        move_up(count: usize);
        move_down(count: usize);
        identify_terminal(intermediate: Option<char>);
        device_status(status: usize);
        move_forward(count: usize);
        move_backward(count: usize);
        move_down_and_cr(count: usize);
        move_up_and_cr(count: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        bell();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(count: usize);
        scroll_down(count: usize);
        insert_blank_lines(count: usize);
        delete_lines(count: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: LineClearMode);
        clear_screen(mode: ClearMode);
        clear_tabs(mode: TabulationClearMode);
        set_tabs(interval: u16);
        reset_state();
        reverse_index();
        terminal_attribute(attr: Attr);
        set_mode(mode: Mode);
        unset_mode(mode: Mode);
        report_mode(mode: Mode);
        set_private_mode(mode: PrivateMode);
        unset_private_mode(mode: PrivateMode);
        report_private_mode(mode: PrivateMode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(index: CharsetIndex);
        configure_charset(index: CharsetIndex, charset: StandardCharset);
        set_color(index: usize, color: Rgb);
        reset_color(index: usize);
        clipboard_store(clipboard: u8, data: &[u8]);
        clipboard_load(clipboard: u8, terminator: &str);
        decaln();
        push_title();
        pop_title();
        text_area_size_pixels();
        text_area_size_chars();
        set_hyperlink(link: Option<Hyperlink>);
        set_mouse_cursor_icon(icon: CursorIcon);
        report_keyboard_mode();
        push_keyboard_mode(mode: KeyboardModes);
        pop_keyboard_modes(count: u16);
        set_keyboard_mode(mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        set_modify_other_keys(mode: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(char_path: ScpCharPath, update_mode: ScpUpdateMode);
    }
}

fn default_color(index: usize) -> Rgb {
    const ANSI: [u32; 16] = [
        0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f,
        0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
    ];
    match index {
        0..16 => {
            let [_, r, g, b] = ANSI[index].to_be_bytes();
            Rgb { r, g, b }
        }
        16..232 => {
            let cube = index - 16;
            let levels = [0, 95, 135, 175, 215, 255];
            Rgb {
                r: levels[cube / 36],
                g: levels[cube / 6 % 6],
                b: levels[cube % 6],
            }
        }
        232..256 => {
            let level = 8 + 10 * (index as u8 - 232);
            Rgb {
                r: level,
                g: level,
                b: level,
            }
        }
        256 | 258 => Rgb {
            r: 229,
            g: 229,
            b: 229,
        },
        _ => Rgb { r: 0, g: 0, b: 0 },
    }
}

/// OSC 7 is parsed separately because the ANSI processor has no working-directory callback.
#[derive(Default)]
pub(super) struct Directory(pub(super) Option<String>);

impl Perform for Directory {
    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if let [b"7", rest @ ..] = params
            && let Some(path) = file_uri_path(&rest.join(&b';'))
        {
            self.0 = Some(path);
        }
    }
}

fn file_uri_path(uri: &[u8]) -> Option<String> {
    let scheme = uri.get(..7)?;
    if !scheme.eq_ignore_ascii_case(b"file://") {
        return None;
    }
    let authority_and_path = &uri[7..];
    let path_start = authority_and_path.iter().position(|byte| *byte == b'/')?;
    let mut path = &authority_and_path[path_start..];
    let mut decoded = Vec::with_capacity(path.len());
    while let Some((&byte, tail)) = path.split_first() {
        if let [b'%', high, low, tail @ ..] = path
            && let (Some(high), Some(low)) = (
                char::from(*high).to_digit(16),
                char::from(*low).to_digit(16),
            )
        {
            decoded.push((high * 16 + low) as u8);
            path = tail;
        } else {
            decoded.push(byte);
            path = tail;
        }
    }
    if decoded.contains(&0) {
        return None;
    }
    String::from_utf8(decoded).ok()
}
