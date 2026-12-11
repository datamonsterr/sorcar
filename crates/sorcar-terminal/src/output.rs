//! Bounded terminal output storage with byte-offset cursors.

/// Default retained output size: 8 MiB.
pub const DEFAULT_OUTPUT_CAP: usize = 8 * 1024 * 1024;
/// Largest cursor value that can be represented exactly by JavaScript numbers.
pub const MAX_SAFE_CURSOR: u64 = 9_007_199_254_740_991;

/// Cursor validation error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CursorError;

impl std::fmt::Display for CursorError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("--cursor must be a non-negative safe integer")
    }
}

impl std::error::Error for CursorError {}

/// Parses a decimal cursor within JavaScript's non-negative safe integer range.
pub fn parse_cursor(value: &str) -> Result<u64, CursorError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CursorError);
    }
    value
        .parse::<u64>()
        .ok()
        .filter(|cursor| *cursor <= MAX_SAFE_CURSOR)
        .ok_or(CursorError)
}

/// Result of reading output from a cursor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadResult {
    /// Newly available bytes.
    pub data: Vec<u8>,
    /// Absolute cursor immediately after the returned data.
    pub next_cursor: u64,
    /// Whether the requested cursor predates the retained tail.
    pub truncated: bool,
}

/// Append-only output log retaining a bounded tail.
pub struct OutputLog {
    bytes: Vec<u8>,
    start_cursor: u64,
    end_cursor: u64,
    cap: usize,
}

impl Default for OutputLog {
    fn default() -> Self {
        Self::with_cap(DEFAULT_OUTPUT_CAP)
    }
}

impl OutputLog {
    /// Creates a log with the default 8 MiB tail capacity.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a log with a configurable retained byte capacity.
    pub fn with_cap(cap: usize) -> Self {
        Self {
            bytes: Vec::new(),
            start_cursor: 0,
            end_cursor: 0,
            cap,
        }
    }

    /// Appends output bytes, discarding the oldest bytes beyond the configured cap.
    pub fn append(&mut self, data: &[u8]) {
        self.end_cursor = self.end_cursor.saturating_add(data.len() as u64);
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > self.cap {
            let discard = self.bytes.len() - self.cap;
            self.bytes.drain(..discard);
            self.start_cursor = self.start_cursor.saturating_add(discard as u64);
        }
    }

    /// Reads bytes after `cursor`, or the complete retained tail when absent.
    pub fn read(&self, cursor: Option<u64>) -> ReadResult {
        let requested = cursor.unwrap_or(0);
        let effective = requested.max(self.start_cursor).min(self.end_cursor);
        let offset = (effective - self.start_cursor) as usize;
        ReadResult {
            data: self.bytes[offset..].to_vec(),
            next_cursor: self.end_cursor,
            truncated: requested < self.start_cursor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_019_output_read_cursor_pages_appended_bytes() {
        let mut log = OutputLog::new();
        log.append(b"ab");
        let first = log.read(None);
        assert_eq!(first.data, b"ab");
        assert_eq!(first.next_cursor, 2);
        log.append(b"c");
        assert_eq!(log.read(Some(first.next_cursor)).data, b"c");
    }

    #[test]
    fn term_019_output_bounded_tail_reports_truncation() {
        let mut log = OutputLog::with_cap(3);
        log.append(b"abcde");
        let result = log.read(Some(0));
        assert_eq!(result.data, b"cde");
        assert_eq!(result.next_cursor, 5);
        assert!(result.truncated);
    }

    #[test]
    fn term_019_output_cursor_requires_nonnegative_safe_integer() {
        assert_eq!(parse_cursor("0"), Ok(0));
        assert_eq!(parse_cursor("9007199254740991"), Ok(MAX_SAFE_CURSOR));
        assert_eq!(
            parse_cursor("9007199254740993").unwrap_err().to_string(),
            "--cursor must be a non-negative safe integer"
        );
        assert!(parse_cursor("-1").is_err());
        assert!(parse_cursor("1.2").is_err());
    }
}
