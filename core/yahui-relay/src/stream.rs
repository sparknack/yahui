//! A byte stream over a relayed WebSocket.
//!
//! The end-to-end TLS channel runs inside: what is written here are TLS
//! records, and the relay sees only those. Writes are coalesced: a chunk
//! waits at most [`Batching::window`] for more, up to [`Batching::max_message`]
//! bytes per WebSocket message, because every message a relay receives is
//! counted (Cloudflare: 20 incoming WebSocket messages are one Durable
//! Object request) and wakes it. A heartbeat (`ping`, answered `pong` by
//! the relay without waking anything) keeps idle connections open through
//! proxies; a connection that hears nothing for [`Batching::dead_after`] is
//! closed.
//!
//! The heartbeat's round trip is the device ↔ relay leg's latency
//! ([`Leg`]): every `pong` answers the oldest `ping` still unanswered; a
//! measurement costs nothing beyond the heartbeat, and [`Leg::ping`] sends
//! one more on request (Network Debug; nothing changes on the relay).

use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// How writes become WebSocket messages, and liveness.
#[derive(Debug, Clone, Copy)]
pub struct Batching {
    /// How long a chunk waits for more before it is sent.
    pub window: Duration,
    /// Largest message sent (bytes).
    pub max_message: usize,
    /// Heartbeat interval while nothing else is sent.
    pub heartbeat: Duration,
    /// Closed when nothing at all arrives for this long.
    pub dead_after: Duration,
}

impl Default for Batching {
    fn default() -> Self {
        Batching {
            window: Duration::from_millis(8),
            max_message: 64 * 1024,
            heartbeat: Duration::from_secs(30),
            dead_after: Duration::from_secs(95),
        }
    }
}

/// Bytes waiting to be written before writers are held back.
const WRITE_LIMIT: usize = 4 * 1024 * 1024;

/// Counters of one stream (tests; Network Debug).
#[derive(Debug, Default)]
pub struct Stats {
    pub messages_out: AtomicU64,
    pub bytes_out: AtomicU64,
    pub messages_in: AtomicU64,
    pub bytes_in: AtomicU64,
    pub heartbeats: AtomicU64,
}

struct Shared {
    pending: AtomicUsize,
    writer: Mutex<Option<Waker>>,
}

/// The device ↔ relay leg of a relayed stream: the round trip of the
/// WebSocket heartbeat (`ping` → the relay's `pong`).
#[derive(Debug)]
pub struct Leg {
    /// `ping`s sent and not answered yet, oldest first, with who waits.
    outstanding: Mutex<VecDeque<(Instant, Option<oneshot::Sender<Duration>>)>>,
    /// The last round trip (µs; 0: none yet).
    last_us: AtomicU64,
    /// Asks the writer to send one `ping` now.
    probe: mpsc::UnboundedSender<oneshot::Sender<Duration>>,
}

/// Unanswered pings kept at most (a relay that never answers).
const OUTSTANDING_MAX: usize = 16;

impl Leg {
    /// The last measured round trip (a heartbeat's or a probe's).
    pub fn last(&self) -> Option<Duration> {
        match self.last_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }

    /// Sends one `ping` now and waits for the relay's `pong`; `None` when
    /// none comes within `timeout` or the stream is closed.
    pub async fn ping(&self, timeout: Duration) -> Option<Duration> {
        let (tx, rx) = oneshot::channel();
        self.probe.send(tx).ok()?;
        tokio::time::timeout(timeout, rx).await.ok()?.ok()
    }

    fn sent(&self, waiter: Option<oneshot::Sender<Duration>>) {
        let mut o = self.outstanding.lock().unwrap();
        if o.len() == OUTSTANDING_MAX {
            o.pop_front();
        }
        o.push_back((Instant::now(), waiter));
    }

    fn pong(&self) {
        let Some((at, waiter)) = self.outstanding.lock().unwrap().pop_front() else {
            return;
        };
        let rtt = at.elapsed();
        self.last_us
            .store((rtt.as_micros() as u64).max(1), Ordering::Relaxed);
        if let Some(w) = waiter {
            let _ = w.send(rtt);
        }
    }
}

/// A relayed byte stream (`AsyncRead + AsyncWrite`).
pub struct WsStream {
    rx: mpsc::Receiver<Vec<u8>>,
    leftover: Vec<u8>,
    pos: usize,
    tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    shared: Arc<Shared>,
    pub stats: Arc<Stats>,
    leg: Arc<Leg>,
    since: Instant,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for WsStream {
    fn drop(&mut self) {
        // The writer ends when its channel closes (it sends a close frame).
        self.tx.take();
        let s = &self.stats;
        tracing::info!(
            secs = self.since.elapsed().as_secs(),
            messages_out = s.messages_out.load(Ordering::Relaxed),
            bytes_out = s.bytes_out.load(Ordering::Relaxed),
            messages_in = s.messages_in.load(Ordering::Relaxed),
            bytes_in = s.bytes_in.load(Ordering::Relaxed),
            heartbeats = s.heartbeats.load(Ordering::Relaxed),
            "relayed stream closed"
        );
        if let Some(t) = self.tasks.first() {
            t.abort(); // the reader
        }
    }
}

impl WsStream {
    /// Wraps a WebSocket that is ready to carry bytes.
    pub fn new<S>(ws: WebSocketStream<S>, batching: Batching) -> WsStream
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (mut sink, mut source) = ws.split();
        let (in_tx, rx) = mpsc::channel::<Vec<u8>>(256);
        let (tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let shared = Arc::new(Shared {
            pending: AtomicUsize::new(0),
            writer: Mutex::new(None),
        });
        let stats = Arc::new(Stats::default());
        let (probe_tx, mut probe_rx) = mpsc::unbounded_channel::<oneshot::Sender<Duration>>();
        let leg = Arc::new(Leg {
            outstanding: Mutex::new(VecDeque::new()),
            last_us: AtomicU64::new(0),
            probe: probe_tx,
        });
        let last_in = Arc::new(Mutex::new(Instant::now()));
        let reader = {
            let stats = stats.clone();
            let last_in = last_in.clone();
            let leg = leg.clone();
            tokio::spawn(async move {
                while let Some(m) = source.next().await {
                    *last_in.lock().unwrap() = Instant::now();
                    match m {
                        Ok(Message::Binary(b)) => {
                            stats.messages_in.fetch_add(1, Ordering::Relaxed);
                            stats.bytes_in.fetch_add(b.len() as u64, Ordering::Relaxed);
                            if in_tx.send(b.to_vec()).await.is_err() {
                                return;
                            }
                        }
                        Ok(Message::Close(_)) | Err(_) => return,
                        // The relay's answer to our heartbeat.
                        Ok(Message::Text(t)) if t.as_str() == "pong" => leg.pong(),
                        Ok(_) => {} // ping (answered by tungstenite), other text
                    }
                }
            })
        };
        let writer = {
            let shared = shared.clone();
            let stats = stats.clone();
            let leg = leg.clone();
            tokio::spawn(async move {
                let mut beat = tokio::time::interval(batching.heartbeat);
                beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                beat.tick().await;
                loop {
                    let first = tokio::select! {
                        m = out_rx.recv() => m,
                        _ = beat.tick() => {
                            if last_in.lock().unwrap().elapsed() > batching.dead_after {
                                break;
                            }
                            stats.heartbeats.fetch_add(1, Ordering::Relaxed);
                            leg.sent(None);
                            if sink.send(Message::text("ping")).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        Some(w) = probe_rx.recv() => {
                            leg.sent(Some(w));
                            if sink.send(Message::text("ping")).await.is_err() {
                                break;
                            }
                            continue;
                        }
                    };
                    let Some(mut buf) = first else { break };
                    // Coalesce: more chunks within the window, up to the bound.
                    let deadline = tokio::time::Instant::now() + batching.window;
                    while buf.len() < batching.max_message {
                        match tokio::time::timeout_at(deadline, out_rx.recv()).await {
                            Ok(Some(more)) => buf.extend_from_slice(&more),
                            Ok(None) | Err(_) => break,
                        }
                    }
                    let total = buf.len();
                    let mut off = 0;
                    let mut failed = false;
                    while off < total {
                        let end = (off + batching.max_message).min(total);
                        stats.messages_out.fetch_add(1, Ordering::Relaxed);
                        stats
                            .bytes_out
                            .fetch_add((end - off) as u64, Ordering::Relaxed);
                        if sink
                            .send(Message::binary(buf[off..end].to_vec()))
                            .await
                            .is_err()
                        {
                            failed = true;
                            break;
                        }
                        off = end;
                    }
                    shared.pending.fetch_sub(total, Ordering::AcqRel);
                    if let Some(w) = shared.writer.lock().unwrap().take() {
                        w.wake();
                    }
                    if failed {
                        break;
                    }
                }
                let _ = sink.send(Message::Close(None)).await;
                let _ = sink.close().await;
            })
        };
        WsStream {
            rx,
            leftover: Vec::new(),
            pos: 0,
            tx: Some(tx),
            shared,
            stats,
            leg,
            since: Instant::now(),
            tasks: vec![reader, writer],
        }
    }
}

impl WsStream {
    /// The device ↔ relay leg (its heartbeat round trip, a probe).
    pub fn leg(&self) -> Arc<Leg> {
        self.leg.clone()
    }
}

impl AsyncRead for WsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if self.pos < self.leftover.len() {
                let n = (self.leftover.len() - self.pos).min(buf.remaining());
                let pos = self.pos;
                buf.put_slice(&self.leftover[pos..pos + n]);
                self.pos += n;
                return Poll::Ready(Ok(()));
            }
            match self.rx.poll_recv(cx) {
                Poll::Ready(Some(b)) => {
                    self.leftover = b;
                    self.pos = 0;
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())), // EOF
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let Some(tx) = self.tx.as_ref() else {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        };
        if self.shared.pending.load(Ordering::Acquire) > WRITE_LIMIT {
            *self.shared.writer.lock().unwrap() = Some(cx.waker().clone());
            if self.shared.pending.load(Ordering::Acquire) > WRITE_LIMIT {
                return Poll::Pending;
            }
        }
        self.shared.pending.fetch_add(data.len(), Ordering::AcqRel);
        if tx.send(data.to_vec()).is_err() {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // Handed to the writer, which sends within the batching window.
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.tx.take();
        Poll::Ready(Ok(()))
    }
}
