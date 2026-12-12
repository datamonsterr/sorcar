//! Streaming UTF-8 decoding and OSC frame extraction.

use std::str;

/// Incremental UTF-8 decoder that retains incomplete trailing code points.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    /// Creates an empty decoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a byte chunk and returns all currently decodable text.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut decoded = String::new();
        let mut consumed = 0;
        while consumed < self.pending.len() {
            match str::from_utf8(&self.pending[consumed..]) {
                Ok(valid) => {
                    decoded.push_str(valid);
                    consumed = self.pending.len();
                }
                Err(error) => {
                    let valid_end = consumed + error.valid_up_to();
                    if valid_end > consumed {
                        if let Ok(valid) = str::from_utf8(&self.pending[consumed..valid_end]) {
                            decoded.push_str(valid);
                        }
                        consumed = valid_end;
                    }
                    match error.error_len() {
                        Some(invalid_len) => {
                            decoded.push('\u{FFFD}');
                            consumed += invalid_len;
                        }
                        None => break,
                    }
                }
            }
        }
        self.pending.drain(..consumed);
        decoded
    }

    /// Flushes a final incomplete sequence as replacement characters.
    pub fn finish(&mut self) -> String {
        let result = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        result
    }
}

/// Incremental scanner for OSC payloads terminated by BEL or ST.
#[derive(Default)]
pub struct OscScanner {
    pending: Vec<u8>,
    in_osc: bool,
    saw_esc: bool,
}

impl OscScanner {
    /// Creates an empty OSC scanner.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds bytes and returns OSC payloads completed by BEL or ESC backslash.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut payloads = Vec::new();
        for &byte in bytes {
            if !self.in_osc {
                if self.saw_esc && byte == b']' {
                    self.in_osc = true;
                    self.saw_esc = false;
                    self.pending.clear();
                } else {
                    self.saw_esc = byte == 0x1b;
                }
            } else if byte == 0x07 {
                payloads.push(String::from_utf8_lossy(&self.pending).into_owned());
                self.pending.clear();
                self.in_osc = false;
                self.saw_esc = false;
            } else if self.saw_esc && byte == b'\\' {
                self.saw_esc = false;
                if !self.pending.is_empty() {
                    self.pending.pop();
                }
                payloads.push(String::from_utf8_lossy(&self.pending).into_owned());
                self.pending.clear();
                self.in_osc = false;
            } else {
                self.pending.push(byte);
                self.saw_esc = byte == 0x1b;
            }
        }
        payloads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_007_utf8_character_survives_chunk_boundary() {
        let mut decoder = Utf8Stream::new();
        assert_eq!(decoder.push(&[0xf0, 0x9f]), "");
        assert_eq!(decoder.push(&[0x90, 0xb3]), "🐳");
        assert_eq!(decoder.finish(), "");
    }

    #[test]
    fn term_007_utf8_invalid_sequence_is_replaced() {
        let mut decoder = Utf8Stream::new();
        assert_eq!(decoder.push(&[0xff]), "�");
    }

    #[test]
    fn term_007_utf8_invalid_byte_does_not_replace_following_split_character() {
        let mut decoder = Utf8Stream::new();
        assert_eq!(decoder.push(&[0xff, 0xf0, 0x9f]), "�");
        assert_eq!(decoder.push(&[0x90, 0xb3]), "🐳");
    }

    #[test]
    fn term_007_utf8_osc_frames_are_reconstructed_once() {
        let mut scanner = OscScanner::new();
        assert!(scanner.push(b"before\x1b]9999;sta").is_empty());
        assert_eq!(scanner.push(b"tus\x07tail\x1b]x\x1b"), ["9999;status"]);
        assert_eq!(scanner.push(b"\\"), ["x"]);
    }

    #[test]
    fn term_007_utf8_osc_start_can_split_after_escape() {
        let mut scanner = OscScanner::new();
        assert!(scanner.push(b"text\x1b").is_empty());
        assert_eq!(scanner.push(b"]payload\x07"), ["payload"]);
    }

    #[test]
    fn term_007_utf8_osc_payload_preserves_split_multibyte_character() {
        let mut scanner = OscScanner::new();
        assert!(
            scanner
                .push(&[0x1b, b']', b'v', b'a', b'l', b'u', b'e', b'=', 0xf0, 0x9f])
                .is_empty()
        );
        assert_eq!(scanner.push(&[0x90, 0xb3, 0x1b, b'\\']), ["value=🐳"]);
    }
}
