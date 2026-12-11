//! Length-prefixed JSON framing over async byte streams.

use std::io;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum permitted frame payload length (16 MiB).
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Serializes `value` as JSON and writes a `u32` little-endian length-prefixed frame.
///
/// Rejects payloads larger than [`MAX_FRAME_BYTES`] with [`io::ErrorKind::InvalidData`].
pub async fn write_frame<T: Serialize + ?Sized>(
    writer: &mut (impl AsyncWrite + Unpin + ?Sized),
    value: &T,
) -> io::Result<()> {
    let mut buf = vec![0u8; 4];
    serde_json::to_writer(&mut buf, value)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let body_len = buf.len() - 4;
    if body_len > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame length {body_len} exceeds maximum {MAX_FRAME_BYTES} bytes"),
        ));
    }
    let len_u32 =
        u32::try_from(body_len).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    buf[..4].copy_from_slice(&len_u32.to_le_bytes());
    writer.write_all(&buf).await?;
    writer.flush().await
}

/// Reads a `u32` little-endian length-prefixed JSON frame.
///
/// Returns `Ok(None)` only on a clean EOF at a frame boundary (zero header bytes read).
/// Partial headers, truncated bodies, invalid JSON, and frames larger than
/// [`MAX_FRAME_BYTES`] return an error (`UnexpectedEof` or `InvalidData`).
pub async fn read_frame<T: DeserializeOwned>(
    reader: &mut (impl AsyncRead + Unpin + ?Sized),
) -> io::Result<Option<T>> {
    let mut header = [0u8; 4];
    let mut read = 0;
    while read < header.len() {
        let n = reader.read(&mut header[read..]).await?;
        if n == 0 {
            if read == 0 {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF while reading frame header",
            ));
        }
        read += n;
    }

    let len_u32 = u32::from_le_bytes(header);
    let max_u32 = u32::try_from(MAX_FRAME_BYTES).unwrap_or(u32::MAX);
    if len_u32 > max_u32 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame length {len_u32} exceeds maximum {MAX_FRAME_BYTES} bytes"),
        ));
    }

    let len =
        usize::try_from(len_u32).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;

    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}
