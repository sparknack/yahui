//! The forward protocol: TCP connections to a loopback port of a machine,
//! carried inside Yahui's own connections, so that a `localhost` link in a
//! message of a remote machine opens that machine's service on every route
//! (local socket, ssh bridge, machine hub, relay; docs/01-overview/01.06-forwarding.md).
//!
//! Two JSON-RPC methods open things; the bytes travel in **binary stream
//! frames** on the same framed connection:
//!
//! - `forward.probe {machine_id, port}`: the source connects to the port on
//!   its own loopback and closes at once; `connection_refused` when nothing
//!   listens there.
//! - `forward.connect {machine_id, port, stream_id}`: the source connects to
//!   the port and the connection becomes stream `stream_id` (chosen by the
//!   sender of the request, unique on that connection; a hub replaces it by
//!   its own id on its link to the source).
//!
//! The target is always the machine's own loopback (`127.0.0.1`, else
//! `::1`): no request names a host, so a forward can never reach another
//! computer. Both methods need **control** permission (the reach equals a
//! terminal's).
//!
//! ## Stream frames
//!
//! A frame whose payload starts with byte `0x00` is a stream frame (a JSON
//! payload never does): `0x00 | kind u8 | stream_id u64 BE | body`.
//!
//! | kind | body |
//! |---|---|
//! | `DATA` (1) | 1..=[`CHUNK_MAX`] bytes of the TCP stream |
//! | `ACK` (2) | `u32 BE`: bytes of `DATA` the receiver wrote out since its last `ACK` |
//! | `EOF` (3) | empty: the sender's side of the TCP connection ended (half close) |
//! | `RESET` (4) | a reason word (UTF-8): the stream is gone both ways |
//!
//! Flow control is a fixed window per direction: a side may have at most
//! [`WINDOW`] bytes of `DATA` not yet acknowledged. A receiver acknowledges
//! after writing [`ACK_EVERY`] bytes to its socket, so memory on every hop
//! stays below one window per stream and direction, and a slow reader
//! stops the remote socket being read. A peer that exceeds the window is
//! reset with `flow_control`. A hub also caps the `DATA` it holds per client
//! connection ([`HUB_BUFFER_PER_CLIENT_MAX`]) and in all
//! ([`HUB_BUFFER_MAX`]): at a cap it stops reading the faster side.
//!
//! Reset reasons: `closed` (the local side gave up), `connection_reset`
//! (a socket error), `idle_timeout` ([`STREAM_IDLE_TIMEOUT`]),
//! `flow_control`, `runtime_offline` (a hub lost its link to the source),
//! `connection_lost` (the connection that carried the stream ended),
//! `client_gone`.

use crate::ids::MachineId;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub use crate::version::{FORWARD, FORWARD_VERSION};

/// `forward.probe`.
pub const FORWARD_PROBE: &str = "forward.probe";
/// `forward.connect`.
pub const FORWARD_CONNECT: &str = "forward.connect";
/// Every request method of the protocol.
pub const FORWARD_METHODS: [&str; 2] = [FORWARD_PROBE, FORWARD_CONNECT];

/// First payload byte of a stream frame.
pub const STREAM_FRAME_MARK: u8 = 0x00;
/// Mark, kind and stream id.
pub const STREAM_HEADER_LEN: usize = 10;
/// Largest `DATA` body (a frame stays far below the 4 MiB frame limit; the
/// relay cuts its WebSocket messages at 64 KiB anyway).
pub const CHUNK_MAX: usize = 64 * 1024;
/// Unacknowledged `DATA` bytes per stream and direction.
pub const WINDOW: u32 = 256 * 1024;
/// A receiver acknowledges once it has written this much.
pub const ACK_EVERY: u32 = WINDOW / 4;
/// A stream with no byte either way for this long is reset (`idle_timeout`).
/// Long, because a dev server's WebSocket may stay quiet.
pub const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How long the source tries to connect to the port.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Forwards one client keeps at once (client library).
pub const FORWARDS_MAX: usize = 16;
/// Open TCP connections of one forward (client library).
pub const STREAMS_PER_FORWARD_MAX: usize = 64;
/// Streams of one client connection on a hub.
pub const STREAMS_PER_CLIENT_MAX: usize = FORWARDS_MAX * STREAMS_PER_FORWARD_MAX;
/// Streams of one connection on a source (a hub's link carries every client).
pub const STREAMS_PER_CONNECTION_MAX: usize = 4096;
/// `DATA` bytes a hub holds in its queues for one client connection, both
/// directions together (the windows alone would allow
/// `STREAMS_PER_CLIENT_MAX × WINDOW × 2`, 512 MiB). At the cap the hub stops
/// reading the side that sends faster until the other catches up; nothing
/// is dropped.
pub const HUB_BUFFER_PER_CLIENT_MAX: usize = 16 * 1024 * 1024;
/// `DATA` bytes one hub holds in its queues for all clients together.
pub const HUB_BUFFER_MAX: usize = 64 * 1024 * 1024;
/// A hub waits this long, without reading a source, for a client at a cap
/// to take any of its bytes; then that client is disconnected (it is not
/// reading) rather than holding up everyone on that source's link.
pub const HUB_BUFFER_STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// `forward.probe` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardProbeParams {
    pub machine_id: MachineId,
    /// 1..=65535 (`invalid_params` otherwise).
    pub port: u16,
}

/// `forward.probe` result: something accepts connections on the port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardProbeResult {
    pub port: u16,
    /// The loopback address that answered (`127.0.0.1:3000`, `[::1]:3000`).
    pub address: String,
}

/// `forward.connect` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardConnectParams {
    pub machine_id: MachineId,
    pub port: u16,
    /// The stream's id in the frames of this connection (sender's choice,
    /// not in use on it).
    pub stream_id: u64,
}

/// `forward.connect` result; the stream's frames may follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardConnectResult {
    pub stream_id: u64,
    pub address: String,
}

/// What a stream frame says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Data,
    Ack,
    Eof,
    Reset,
}

impl FrameKind {
    fn byte(self) -> u8 {
        match self {
            FrameKind::Data => 1,
            FrameKind::Ack => 2,
            FrameKind::Eof => 3,
            FrameKind::Reset => 4,
        }
    }

    fn from_byte(b: u8) -> Option<FrameKind> {
        Some(match b {
            1 => FrameKind::Data,
            2 => FrameKind::Ack,
            3 => FrameKind::Eof,
            4 => FrameKind::Reset,
            _ => return None,
        })
    }
}

/// A decoded stream frame (borrowing the payload).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFrame<'a> {
    pub kind: FrameKind,
    pub stream_id: u64,
    pub body: &'a [u8],
}

impl StreamFrame<'_> {
    /// The acknowledged byte count of an `ACK`.
    pub fn ack(&self) -> Option<u32> {
        (self.kind == FrameKind::Ack)
            .then(|| <[u8; 4]>::try_from(self.body).ok().map(u32::from_be_bytes))
            .flatten()
    }

    /// The reason of a `RESET`.
    pub fn reason(&self) -> &str {
        std::str::from_utf8(self.body).unwrap_or("reset")
    }
}

/// Whether a frame payload is a stream frame (not JSON).
pub fn is_stream_frame(payload: &[u8]) -> bool {
    payload.first() == Some(&STREAM_FRAME_MARK)
}

/// Decodes a stream frame; `None` when malformed.
pub fn decode(payload: &[u8]) -> Option<StreamFrame<'_>> {
    if payload.len() < STREAM_HEADER_LEN || payload[0] != STREAM_FRAME_MARK {
        return None;
    }
    let kind = FrameKind::from_byte(payload[1])?;
    let stream_id = u64::from_be_bytes(payload[2..10].try_into().ok()?);
    let body = &payload[STREAM_HEADER_LEN..];
    let ok = match kind {
        FrameKind::Data => !body.is_empty() && body.len() <= CHUNK_MAX,
        FrameKind::Ack => body.len() == 4,
        FrameKind::Eof => body.is_empty(),
        FrameKind::Reset => body.len() <= 64,
    };
    ok.then_some(StreamFrame {
        kind,
        stream_id,
        body,
    })
}

fn encode(kind: FrameKind, stream_id: u64, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(STREAM_HEADER_LEN + body.len());
    v.push(STREAM_FRAME_MARK);
    v.push(kind.byte());
    v.extend_from_slice(&stream_id.to_be_bytes());
    v.extend_from_slice(body);
    v
}

/// A `DATA` frame (`data`: 1..=[`CHUNK_MAX`] bytes).
pub fn data_frame(stream_id: u64, data: &[u8]) -> Vec<u8> {
    debug_assert!(!data.is_empty() && data.len() <= CHUNK_MAX);
    encode(FrameKind::Data, stream_id, data)
}

/// An `ACK` frame.
pub fn ack_frame(stream_id: u64, bytes: u32) -> Vec<u8> {
    encode(FrameKind::Ack, stream_id, &bytes.to_be_bytes())
}

/// An `EOF` frame.
pub fn eof_frame(stream_id: u64) -> Vec<u8> {
    encode(FrameKind::Eof, stream_id, &[])
}

/// A `RESET` frame.
pub fn reset_frame(stream_id: u64, reason: &str) -> Vec<u8> {
    let r = reason.as_bytes();
    encode(FrameKind::Reset, stream_id, &r[..r.len().min(64)])
}

/// Replaces the stream id of an encoded stream frame in place (a hub maps
/// ids between a client connection and its link to the source).
pub fn set_stream_id(payload: &mut [u8], stream_id: u64) {
    if payload.len() >= STREAM_HEADER_LEN {
        payload[2..10].copy_from_slice(&stream_id.to_be_bytes());
    }
}

#[cfg(feature = "tokio")]
pub mod pump;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_reject_garbage() {
        let d = data_frame(7, b"hello");
        assert!(is_stream_frame(&d));
        let f = decode(&d).unwrap();
        assert_eq!(
            (f.kind, f.stream_id, f.body),
            (FrameKind::Data, 7, &b"hello"[..])
        );
        let a = ack_frame(u64::MAX, 4096);
        assert_eq!(decode(&a).unwrap().ack(), Some(4096));
        assert_eq!(decode(&eof_frame(1)).unwrap().kind, FrameKind::Eof);
        let r = reset_frame(2, "idle_timeout");
        assert_eq!(decode(&r).unwrap().reason(), "idle_timeout");
        let mut m = data_frame(1, b"x");
        set_stream_id(&mut m, 99);
        assert_eq!(decode(&m).unwrap().stream_id, 99);
        // JSON is never a stream frame; malformed frames are refused.
        assert!(!is_stream_frame(b"{\"jsonrpc\":\"2.0\"}"));
        assert!(decode(&[0, 1, 0]).is_none());
        assert!(decode(&encode(FrameKind::Data, 1, &[])).is_none());
        assert!(decode(&encode(FrameKind::Ack, 1, &[1, 2])).is_none());
        assert!(decode(&[0, 9, 0, 0, 0, 0, 0, 0, 0, 1]).is_none());
        assert!(decode(&encode(FrameKind::Data, 1, &vec![0; CHUNK_MAX + 1])).is_none());
    }
}
