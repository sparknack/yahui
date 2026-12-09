//! Length-prefixed framing (architecture §5.1, §5.5).
//!
//! A frame is a 4-byte big-endian payload length followed by that many bytes
//! of UTF-8 JSON. Payloads larger than [`MAX_FRAME_LEN`] are rejected. The
//! same framing is used client↔hub and hub↔source.
//!
//! Two layers are provided:
//! - pure buffer functions ([`encode_frame`], [`decode_frame`], [`FrameDecoder`])
//!   that an async wrapper can drive;
//! - blocking helpers over [`std::io::Read`] / [`std::io::Write`].
//!
//! Compressed payloads (protocol/README.md "Compressed frames"): once a
//! client and its hub agreed `deflate` in `session.hello`, either side may
//! send a JSON payload as [`COMPRESSED`] followed by its raw DEFLATE
//! ([`compress_payload`], [`decompress_payload`]). Each payload is
//! compressed on its own: nothing carries from one frame to the next.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{self, Read, Write};

/// Maximum payload length in bytes (4 MiB). A payload of exactly this length is accepted.
pub const MAX_FRAME_LEN: usize = 4 * 1024 * 1024;
/// Length of the big-endian length prefix.
pub const HEADER_LEN: usize = 4;

/// First byte of a compressed payload: the rest is the raw DEFLATE
/// (RFC 1951) of one JSON payload. (`0x00` starts a stream frame; JSON
/// starts with `{`.)
pub const COMPRESSED: u8 = 0x01;
/// The frame codec named in `session.hello` (`compression`).
pub const DEFLATE: &str = "deflate";
/// Payloads shorter than this are sent as they are.
pub const COMPRESS_MIN: usize = 256;
/// DEFLATE level: 3 compresses transcript pages within 4% of level 6 in
/// about 60% of its time.
const DEFLATE_LEVEL: u8 = 3;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame payload of {0} bytes exceeds the {MAX_FRAME_LEN} byte limit")]
    TooLarge(usize),
    #[error("stream ended inside a frame ({got} of {expected} bytes)")]
    Truncated { expected: usize, got: usize },
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// A compressed payload that is not valid DEFLATE or that inflates
    /// past [`MAX_FRAME_LEN`].
    #[error("compressed payload: {0}")]
    Compressed(String),
}

/// The codec a hub agrees to from the client's `compression` list: the
/// first one it implements (only `deflate`).
pub fn pick_codec(offered: &[String]) -> Option<&'static str> {
    offered.iter().find(|c| *c == DEFLATE).map(|_| DEFLATE)
}

/// Whether `payload` is a compressed payload.
pub fn is_compressed(payload: &[u8]) -> bool {
    payload.first() == Some(&COMPRESSED)
}

/// The compressed form of a JSON `payload`, for a connection that agreed
/// `deflate`: `None` (send it as it is) when it is shorter than
/// [`COMPRESS_MIN`], is a stream frame, or does not get smaller.
pub fn compress_payload(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < COMPRESS_MIN || payload.first().is_some_and(|b| *b <= COMPRESSED) {
        return None;
    }
    let packed = miniz_oxide::deflate::compress_to_vec(payload, DEFLATE_LEVEL);
    if packed.len() + 1 >= payload.len() {
        return None;
    }
    let mut out = Vec::with_capacity(packed.len() + 1);
    out.push(COMPRESSED);
    out.extend_from_slice(&packed);
    Some(out)
}

/// The payload a received frame carries: a compressed payload inflated
/// (to at most [`MAX_FRAME_LEN`] bytes), anything else as it came.
pub fn decompress_payload(payload: Vec<u8>) -> Result<Vec<u8>, FrameError> {
    if !is_compressed(&payload) {
        return Ok(payload);
    }
    miniz_oxide::inflate::decompress_to_vec_with_limit(&payload[1..], MAX_FRAME_LEN)
        .map_err(|e| FrameError::Compressed(e.to_string()))
}

/// Appends one frame for `payload` to `out`.
pub fn encode_frame_into(payload: &[u8], out: &mut Vec<u8>) -> Result<(), FrameError> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(payload.len()));
    }
    out.reserve(HEADER_LEN + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// Encodes one frame for `payload`.
pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    let mut out = Vec::new();
    encode_frame_into(payload, &mut out)?;
    Ok(out)
}

/// Serializes `value` as JSON and encodes it as one frame.
pub fn encode_message<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, FrameError> {
    let payload = serde_json::to_vec(value)?;
    encode_frame(&payload)
}

/// Tries to decode one frame from the front of `buf`.
///
/// Returns `Ok(None)` when more bytes are needed, `Ok(Some((payload, consumed)))`
/// when a whole frame is present, and an error as soon as the header announces
/// an oversize payload (before the body arrives).
pub fn decode_frame(buf: &[u8]) -> Result<Option<(&[u8], usize)>, FrameError> {
    if buf.len() < HEADER_LEN {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let end = HEADER_LEN + len;
    if buf.len() < end {
        return Ok(None);
    }
    Ok(Some((&buf[HEADER_LEN..end], end)))
}

/// Incremental decoder: push arbitrary byte chunks, pop whole payloads.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends received bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Pops the next complete payload, if any.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        match decode_frame(&self.buf)? {
            None => Ok(None),
            Some((payload, consumed)) => {
                let payload = payload.to_vec();
                self.buf.drain(..consumed);
                Ok(Some(payload))
            }
        }
    }

    /// Bytes buffered but not yet returned as a frame.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Call at end of stream: errors if a partial frame remains.
    pub fn finish(&self) -> Result<(), FrameError> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let expected = if self.buf.len() < HEADER_LEN {
            HEADER_LEN
        } else {
            HEADER_LEN
                + u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize
        };
        Err(FrameError::Truncated {
            expected,
            got: self.buf.len(),
        })
    }
}

/// Reads exactly `buf.len()` bytes; returns how many were read before EOF.
fn read_full<R: Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// Reads one frame. Returns `Ok(None)` on clean EOF at a frame boundary;
/// EOF inside a header or body is [`FrameError::Truncated`].
pub fn read_frame<R: Read + ?Sized>(r: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut header = [0u8; HEADER_LEN];
    let got = read_full(r, &mut header)?;
    if got == 0 {
        return Ok(None);
    }
    if got < HEADER_LEN {
        return Err(FrameError::Truncated {
            expected: HEADER_LEN,
            got,
        });
    }
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut payload = vec![0u8; len];
    let got = read_full(r, &mut payload)?;
    if got < len {
        return Err(FrameError::Truncated {
            expected: HEADER_LEN + len,
            got: HEADER_LEN + got,
        });
    }
    Ok(Some(payload))
}

/// Writes one frame (header and payload) and flushes nothing.
pub fn write_frame<W: Write + ?Sized>(w: &mut W, payload: &[u8]) -> Result<(), FrameError> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(payload.len()));
    }
    w.write_all(&(payload.len() as u32).to_be_bytes())?;
    w.write_all(payload)?;
    Ok(())
}

/// Reads one frame and parses it as JSON. `Ok(None)` on clean EOF.
pub fn read_message<T: DeserializeOwned, R: Read + ?Sized>(
    r: &mut R,
) -> Result<Option<T>, FrameError> {
    match read_frame(r)? {
        None => Ok(None),
        Some(payload) => Ok(Some(serde_json::from_slice(&payload)?)),
    }
}

/// Serializes `value` as JSON and writes it as one frame.
pub fn write_message<T: Serialize + ?Sized, W: Write + ?Sized>(
    w: &mut W,
    value: &T,
) -> Result<(), FrameError> {
    let payload = serde_json::to_vec(value)?;
    write_frame(w, &payload)
}
