//! Encoding of terminal input actions and bracketed paste payloads.

/// Maximum sanitized paste body size that is sent without bracketed-paste framing.
pub const UNFRAMED_AGENT_INPUT_MAX_BYTES: usize = 512;

/// Encodes text plus an optional Enter key as PTY bytes.
pub fn encode_send_request(text: Option<&str>, enter: bool) -> Vec<u8> {
    let mut bytes = text.unwrap_or_default().as_bytes().to_vec();
    if enter {
        bytes.push(b'\r');
    }
    bytes
}

/// Sanitizes and frames text with terminal bracketed-paste markers.
pub fn encode_bracketed_paste(text: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    let sanitized = normalized.replace('\x1b', "␛");
    format!("\x1b[200~{sanitized}\x1b[201~").into_bytes()
}

/// Sanitizes pasted text and frames multiline or long content with bracketed-paste markers.
pub fn encode_paste(text: &str) -> Vec<u8> {
    let sanitized = text.replace('\x1b', "␛");
    if (text.contains('\r') || text.contains('\n'))
        || sanitized.len() > UNFRAMED_AGENT_INPUT_MAX_BYTES
    {
        encode_bracketed_paste(text)
    } else {
        sanitized.into_bytes()
    }
}

/// Key values supported by the headless terminal input encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    /// Enter/Return.
    Enter,
    /// Control-C.
    CtrlC,
    /// Control-U.
    CtrlU,
    /// Backspace.
    Backspace,
    /// Tab.
    Tab,
    /// Escape.
    Escape,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
}

/// Modifier keys held alongside a key press.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers {
    /// Shift is held.
    pub shift: bool,
    /// Control is held.
    pub ctrl: bool,
    /// Alt is held.
    pub alt: bool,
}

/// Terminal keyboard protocol used for modified Enter encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputMode {
    /// Conventional terminal key sequences.
    Standard,
    /// Kitty/CSI-u keyboard protocol is enabled.
    CsiU,
}

/// Encodes a terminal key press. Shift+Enter produces a non-submitting newline.
pub fn encode_key(key: Key, modifiers: Modifiers, mode: InputMode) -> Vec<u8> {
    if key == Key::Enter && modifiers.shift {
        return match mode {
            InputMode::CsiU => b"\x1b[13;2u".to_vec(),
            InputMode::Standard => encode_bracketed_paste("\n"),
        };
    }
    let sequence: &[u8] = match key {
        Key::Enter => b"\r",
        Key::CtrlC => b"\x03",
        Key::CtrlU => b"\x15",
        Key::Backspace => b"\x7f",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::Up => b"\x1b[A",
        Key::Down => b"\x1b[B",
        Key::Right => b"\x1b[C",
        Key::Left => b"\x1b[D",
    };
    sequence.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_020_input_text_and_enter_use_carriage_return() {
        assert_eq!(encode_send_request(Some("ls"), true), b"ls\r");
        assert_eq!(encode_send_request(None, true), b"\r");
    }

    #[test]
    fn term_020_input_neutralizes_embedded_paste_end_marker() {
        assert_eq!(
            encode_bracketed_paste("a\n\x1b[201~b"),
            "\x1b[200~a\r␛[201~b\x1b[201~".as_bytes()
        );
    }

    #[test]
    fn term_020_input_single_line_paste_is_sanitized_and_unframed() {
        assert_eq!(encode_paste("hello\x1bworld"), "hello␛world".as_bytes());
    }

    #[test]
    fn term_020_input_multiline_paste_is_bracketed() {
        assert_eq!(
            encode_paste("first\nsecond"),
            b"\x1b[200~first\rsecond\x1b[201~"
        );
    }

    #[test]
    fn term_020_input_long_single_line_paste_is_bracketed() {
        let text = "x".repeat(UNFRAMED_AGENT_INPUT_MAX_BYTES + 1);
        let encoded = encode_paste(&text);
        assert!(encoded.starts_with(b"\x1b[200~"));
        assert!(encoded.ends_with(b"\x1b[201~"));
    }

    #[test]
    fn term_013_input_shift_enter_is_non_submitting() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(
            encode_key(Key::Enter, shift, InputMode::CsiU),
            b"\x1b[13;2u"
        );
        assert_eq!(
            encode_key(Key::Enter, shift, InputMode::Standard),
            b"\x1b[200~\r\x1b[201~"
        );
    }

    #[test]
    fn term_020_input_encodes_common_terminal_keys() {
        assert_eq!(
            encode_key(Key::CtrlC, Modifiers::default(), InputMode::Standard),
            b"\x03"
        );
        assert_eq!(
            encode_key(Key::CtrlU, Modifiers::default(), InputMode::Standard),
            b"\x15"
        );
        assert_eq!(
            encode_key(Key::Backspace, Modifiers::default(), InputMode::Standard),
            b"\x7f"
        );
        assert_eq!(
            encode_key(Key::Tab, Modifiers::default(), InputMode::Standard),
            b"\t"
        );
        assert_eq!(
            encode_key(Key::Escape, Modifiers::default(), InputMode::Standard),
            b"\x1b"
        );
        assert_eq!(
            encode_key(Key::Up, Modifiers::default(), InputMode::Standard),
            b"\x1b[A"
        );
        assert_eq!(
            encode_key(Key::Down, Modifiers::default(), InputMode::Standard),
            b"\x1b[B"
        );
        assert_eq!(
            encode_key(Key::Left, Modifiers::default(), InputMode::Standard),
            b"\x1b[D"
        );
        assert_eq!(
            encode_key(Key::Right, Modifiers::default(), InputMode::Standard),
            b"\x1b[C"
        );
    }
}
