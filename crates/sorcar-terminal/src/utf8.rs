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
        match str::from_utf8(&self.pending) {
            Ok(valid) => {
                let result = valid.to_owned();
                self.pending.clear();
                result
            }
            Err(error) => {
                let valid_end = error.valid_up_to();
                let mut result = String::from_utf8_lossy(&self.pending[..valid_end]).into_owned();
                if error.error_len().is_some() {
                    result.push_str(&String::from_utf8_lossy(&self.pending[valid_end..]));
                    self.pending.clear();
                } else {
                    self.pending.drain(..valid_end);
                }
                result
            }
        }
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
                self.pending.push(byte);
                while ![b"\x1b]".as_slice()]
                    .iter()
                    .any(|prefix| self.pending.ends_with(prefix))
                    && self.pending.len() > 1
                {
                    self.pending.remove(0);
                }
                if self.pending.ends_with(b"\x1b]") {
                    self.pending.clear();
                    self.in_osc = true;
                }
            } else if byte == 0x07 {
                payloads.push(String::from_utf8_lossy(&self.pending).into_owned());
                self.pending.clear();
                self.in_osc = false;
            } else if byte == b'\\' && self.pending.last() == Some(&0x1b) {
                self.pending.pop();
                payloads.push(String::from_utf8_lossy(&self.pending).into_owned());
                self.pending.clear();
                self.in_osc = false;
            } else {
                self.pending.push(byte);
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
    fn term_007_utf8_osc_frames_are_reconstructed_once() {
        let mut scanner = OscScanner::new();
        assert!(scanner.push(b"before\x1b]9999;sta").is_empty());
        assert_eq!(scanner.push(b"tus\x07tail\x1b]x\x1b"), ["9999;status"]);
        assert_eq!(scanner.push(b"\\"), ["x"]);
    }
}
