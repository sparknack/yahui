//! Async framing (4-byte big-endian length + JSON, arch §5.1/§5.5) and the
//! bounded per-connection outbound queue.

use crate::budget::Held;
use std::collections::VecDeque;
use std::sync::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;
use yahui_protocol::frame::{compress_payload, encode_frame, HEADER_LEN, MAX_FRAME_LEN};
use yahui_protocol::network::Purpose;

/// Reads one frame; `Ok(None)` on a clean EOF at a frame boundary.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; HEADER_LEN];
    match r.read_exact(&mut header).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame of {len} bytes exceeds the limit"),
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// Writes one frame and flushes.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, payload: &[u8]) -> std::io::Result<()> {
    let frame = encode_frame(payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    w.write_all(&frame).await?;
    w.flush().await
}

struct QueueInner {
    /// Payloads with what they are for (Network Debug counts them when
    /// written) and whether they go out compressed.
    frames: VecDeque<(Vec<u8>, Purpose, bool)>,
    /// Forward stream frames (not counted against the bound: the streams'
    /// windows bound them, and the hub checks every window; see
    /// `crate::link`, and the hub's budgets, `crate::budget`). Written after
    /// everything else.
    streams: VecDeque<(Vec<u8>, Option<Held>)>,
    bytes: usize,
    closed: bool,
    overflowed: bool,
    /// Payloads pushed from now on are compressed when popped
    /// ([`OutQueue::compress_from_now`]).
    compress: bool,
}

/// A byte-bounded FIFO of encoded payloads. Pushing past the bound marks the
/// queue overflowed and closed: the owner disconnects that peer instead of
/// blocking anyone else (arch §6.3 "排队总量有界").
pub struct OutQueue {
    inner: Mutex<QueueInner>,
    notify: Notify,
    limit: usize,
}

impl OutQueue {
    pub fn new(limit: usize) -> OutQueue {
        OutQueue {
            inner: Mutex::new(QueueInner {
                frames: VecDeque::new(),
                streams: VecDeque::new(),
                bytes: 0,
                closed: false,
                overflowed: false,
                compress: false,
            }),
            notify: Notify::new(),
            limit,
        }
    }

    /// Queues a payload. Returns false when the queue is closed or this push
    /// overflowed it (the queue is then closed and emptied).
    pub fn push(&self, payload: Vec<u8>, purpose: Purpose) -> bool {
        let mut q = self.inner.lock().unwrap();
        if q.closed {
            return false;
        }
        if q.bytes + payload.len() > self.limit {
            q.overflowed = true;
            q.closed = true;
            q.frames.clear();
            q.streams.clear();
            q.bytes = 0;
            drop(q);
            self.notify.notify_one();
            return false;
        }
        q.bytes += payload.len();
        let compress = q.compress;
        q.frames.push_back((payload, purpose, compress));
        drop(q);
        self.notify.notify_one();
        true
    }

    /// Queues a forward stream frame. `false` when the queue is closed.
    pub fn push_stream(&self, frame: Vec<u8>, held: Option<Held>) -> bool {
        let mut q = self.inner.lock().unwrap();
        if q.closed {
            return false;
        }
        q.streams.push_back((frame, held));
        drop(q);
        self.notify.notify_one();
        true
    }

    /// The next forward stream frame and its charge, if one is queued
    /// (never waits).
    pub fn try_pop_stream(&self) -> Option<(Vec<u8>, Option<Held>)> {
        self.inner.lock().unwrap().streams.pop_front()
    }

    /// The connection agreed compressed frames (`session.hello`
    /// `compression`): payloads pushed from now on are handed out by
    /// [`OutQueue::try_pop`] and [`OutQueue::pop`] as they go on the wire,
    /// compressed when that makes them smaller
    /// ([`yahui_protocol::frame::compress_payload`]). Those already queued
    /// (the hello's answer) go out as they are.
    pub fn compress_from_now(&self) {
        self.inner.lock().unwrap().compress = true;
    }

    /// Whether payloads pushed now are compressed.
    pub fn compressing(&self) -> bool {
        self.inner.lock().unwrap().compress
    }

    /// Next payload as it goes on the wire; `None` once closed and drained.
    pub async fn pop(&self) -> Option<(Vec<u8>, Purpose)> {
        loop {
            let notified = self.notify.notified();
            {
                let mut q = self.inner.lock().unwrap();
                if let Some(f) = q.frames.pop_front() {
                    q.bytes -= f.0.len();
                    drop(q);
                    return Some(wire(f));
                }
                if q.closed {
                    return None;
                }
            }
            notified.await;
        }
    }

    /// The next payload as it goes on the wire, if one is queued (never
    /// waits).
    pub fn try_pop(&self) -> Option<(Vec<u8>, Purpose)> {
        let mut q = self.inner.lock().unwrap();
        let f = q.frames.pop_front()?;
        q.bytes -= f.0.len();
        drop(q);
        Some(wire(f))
    }

    /// Whether the queue is closed and nothing is left to write.
    pub fn is_done(&self) -> bool {
        let q = self.inner.lock().unwrap();
        q.closed && q.frames.is_empty()
    }

    /// Wakes the writer (another source of payloads, e.g. a terminal view,
    /// has something for it). A wake with no waiter is kept for the next wait.
    pub fn wake(&self) {
        self.notify.notify_one();
    }

    /// Waits for the next wake or push (see [`OutQueue::wake`]).
    pub async fn wait(&self) {
        self.notify.notified().await
    }

    /// Closes the queue; already queued payloads are still delivered.
    pub fn close(&self) {
        self.inner.lock().unwrap().closed = true;
        self.notify.notify_one();
    }

    /// Closes and drops everything queued.
    pub fn abort(&self) {
        let mut q = self.inner.lock().unwrap();
        q.closed = true;
        q.frames.clear();
        q.streams.clear();
        q.bytes = 0;
        drop(q);
        self.notify.notify_one();
    }

    pub fn overflowed(&self) -> bool {
        self.inner.lock().unwrap().overflowed
    }
}

/// A popped payload as it goes on the wire: compressed (outside the
/// queue's lock) when it was pushed to be and that makes it smaller.
fn wire((payload, purpose, compress): (Vec<u8>, Purpose, bool)) -> (Vec<u8>, Purpose) {
    match compress.then(|| compress_payload(&payload)).flatten() {
        Some(c) => (c, purpose),
        None => (payload, purpose),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_queue_overflows_and_closes() {
        let q = OutQueue::new(10);
        assert!(q.push(vec![0; 6], Purpose::Other));
        assert!(!q.push(vec![0; 6], Purpose::Other));
        assert!(q.overflowed());
        assert_eq!(q.pop().await, None);
        let q = OutQueue::new(10);
        assert!(q.push(vec![1; 4], Purpose::Catalog));
        q.close();
        assert_eq!(q.pop().await, Some((vec![1; 4], Purpose::Catalog)));
        assert_eq!(q.pop().await, None);
    }

    /// What is queued before compression is agreed (the hello's answer)
    /// goes out as it is; what is pushed after goes out compressed when it
    /// is long enough to gain, and inflates to what was pushed.
    #[tokio::test]
    async fn payloads_pushed_after_compress_from_now_go_out_compressed() {
        use yahui_protocol::frame::{decompress_payload, is_compressed, COMPRESS_MIN};
        let long = |tag: &str| {
            let mut v = format!(
                r#"{{"jsonrpc":"2.0","method":"watch.event","params":{{"tag":"{tag}","items":["#
            )
            .into_bytes();
            while v.len() < 4 * COMPRESS_MIN {
                v.extend_from_slice(
                    br#"{"kind":"assistant_message","text":"the same words again"},"#,
                );
            }
            v.extend_from_slice(b"{}]}}");
            v
        };
        let q = OutQueue::new(1 << 20);
        assert!(!q.compressing());
        q.push(long("hello answer"), Purpose::Other);
        q.compress_from_now();
        assert!(q.compressing());
        q.push(long("snapshot"), Purpose::Agent);
        let short = br#"{"jsonrpc":"2.0","id":"r2","result":{}}"#.to_vec();
        q.push(short.clone(), Purpose::Other);
        let (first, _) = q.try_pop().unwrap();
        assert_eq!(first, long("hello answer"));
        let (second, purpose) = q.pop().await.unwrap();
        assert_eq!(purpose, Purpose::Agent);
        assert!(is_compressed(&second));
        assert!(
            second.len() * 4 < long("snapshot").len(),
            "{} bytes",
            second.len()
        );
        assert_eq!(decompress_payload(second).unwrap(), long("snapshot"));
        assert_eq!(q.try_pop().unwrap().0, short);
    }
}
