//! Newline-delimited JSON framing with a 1 MiB maximum line cap.

use std::io;

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

/// Maximum permitted byte length of a single JSON-RPC line (1 MiB, excluding newline).
pub const MAX_LINE_BYTES: usize = 1_048_576;

/// Result of reading one frame from a newline-delimited stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A non-empty line within [`MAX_LINE_BYTES`].
    Line(String),
    /// A line exceeded [`MAX_LINE_BYTES`]; its remainder up to `\n` was discarded.
    TooLarge,
    /// End of stream.
    Eof,
}

/// Asynchronous newline-delimited frame reader enforcing [`MAX_LINE_BYTES`].
#[derive(Debug)]
pub struct LineReader<R> {
    reader: BufReader<R>,
    max_bytes: usize,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    /// Creates a new [`LineReader`] with the default [`MAX_LINE_BYTES`] cap.
    pub fn new(inner: R) -> Self {
        Self::with_max_bytes(inner, MAX_LINE_BYTES)
    }

    /// Creates a new [`LineReader`] with a custom byte cap per line.
    pub fn with_max_bytes(inner: R, max_bytes: usize) -> Self {
        Self {
            reader: BufReader::new(inner),
            max_bytes,
        }
    }

    /// Reads the next non-blank frame, skipping whitespace-only lines.
    pub async fn read_frame(&mut self) -> io::Result<Frame> {
        let mut buf_line = Vec::new();
        let mut oversized = false;

        loop {
            let chunk = self.reader.fill_buf().await?;
            if chunk.is_empty() {
                if oversized {
                    return Ok(Frame::TooLarge);
                }
                if buf_line.is_empty() {
                    return Ok(Frame::Eof);
                }
                return finalize_line(buf_line).map(|opt| opt.map_or(Frame::Eof, Frame::Line));
            }

            if let Some(newline_pos) = chunk.iter().position(|&b| b == b'\n') {
                if oversized {
                    self.reader.consume(newline_pos + 1);
                    return Ok(Frame::TooLarge);
                }
                let segment = &chunk[..newline_pos];
                let segment = segment.strip_suffix(b"\r").unwrap_or(segment);
                if buf_line.len() + segment.len() > self.max_bytes {
                    self.reader.consume(newline_pos + 1);
                    return Ok(Frame::TooLarge);
                }
                buf_line.extend_from_slice(segment);
                self.reader.consume(newline_pos + 1);

                if let Some(line) = finalize_line(buf_line)? {
                    return Ok(Frame::Line(line));
                }
                buf_line = Vec::new();
                continue;
            }

            let len = chunk.len();
            if oversized {
                self.reader.consume(len);
                continue;
            }
            if buf_line.len() + len > self.max_bytes {
                // Allow a trailing '\r' at the boundary only if followed by '\n', which we don't know yet.
                // Check strict byte count (> max_bytes) to bound memory strictly.
                oversized = true;
                buf_line.clear();
                self.reader.consume(len);
                continue;
            }
            buf_line.extend_from_slice(chunk);
            self.reader.consume(len);
        }
    }
}

fn finalize_line(mut bytes: Vec<u8>) -> io::Result<Option<String>> {
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    let text =
        String::from_utf8(bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if text.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(text))
    }
}

/// Serializes `value` as a single JSON line terminated by `\n` and flushes `writer`.
pub async fn write_json_line<W: AsyncWrite + Unpin, T: Serialize + ?Sized>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    let mut bytes =
        serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await
}
