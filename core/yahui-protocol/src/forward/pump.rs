//! One end of a stream: a TCP socket on one side, stream frames on the
//! other (the source's connection to the port; the client library's
//! accepted local connection). Both ends run this same code.
//!
//! Three tasks per stream: the reader (socket → `DATA`, only while the
//! peer's window has room, so a slow peer stops the socket being read),
//! the writer (`DATA` → socket, then `ACK`; separate from the reader so a
//! server that answers while it reads cannot deadlock us) and an idle
//! watchdog. The reader starts only on [`Pump::start`]: the source starts
//! it once its `forward.connect` answer is written, so no `DATA` overtakes
//! the answer.

use super::{
    ack_frame, data_frame, eof_frame, reset_frame, FrameKind, StreamFrame, ACK_EVERY, CHUNK_MAX,
    STREAM_IDLE_TIMEOUT, WINDOW,
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch, Notify};

/// Where a stream's frames go (toward the peer).
pub trait FrameSink: Send + Sync + 'static {
    /// Queues one encoded stream frame. `false`: the connection is gone.
    fn send_frame(&self, frame: Vec<u8>) -> bool;
}

/// Bounds of one stream end.
#[derive(Debug, Clone, Copy)]
pub struct PumpOptions {
    pub window: u32,
    pub ack_every: u32,
    pub chunk: usize,
    pub idle_timeout: Duration,
}

impl Default for PumpOptions {
    fn default() -> Self {
        PumpOptions {
            window: WINDOW,
            ack_every: ACK_EVERY,
            chunk: CHUNK_MAX,
            idle_timeout: STREAM_IDLE_TIMEOUT,
        }
    }
}

/// Byte counters of one stream end.
#[derive(Debug, Default)]
pub struct PumpStats {
    /// Bytes read from the local socket and sent to the peer.
    pub sent: AtomicU64,
    /// Bytes received from the peer and written to the local socket.
    pub received: AtomicU64,
}

/// How a stream ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PumpEnd {
    /// Both directions ended (EOF each way).
    Closed,
    /// Reset; `local`: by this end (the reason was sent to the peer).
    Reset { reason: String, local: bool },
}

type OnEnd = Box<dyn FnOnce(PumpEnd) + Send>;

enum In {
    Data(Vec<u8>),
    Eof,
}

struct Shared {
    id: u64,
    opts: PumpOptions,
    sink: Arc<dyn FrameSink>,
    /// Bytes the peer's window still takes.
    credit: Mutex<u32>,
    credit_changed: Notify,
    /// `DATA` received and not yet acknowledged (the peer's view of our window).
    outstanding: AtomicU64,
    inbound: mpsc::UnboundedSender<In>,
    last_active: Mutex<Instant>,
    start: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    read_done: AtomicBool,
    write_done: AtomicBool,
    peer_eof: AtomicBool,
    on_end: Mutex<Option<OnEnd>>,
    stats: Arc<PumpStats>,
}

/// One stream end. Cheap to clone.
#[derive(Clone)]
pub struct Pump {
    sh: Arc<Shared>,
}

impl std::fmt::Debug for Pump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pump").field("id", &self.sh.id).finish()
    }
}

impl Shared {
    fn touch(&self) {
        *self.last_active.lock().unwrap() = Instant::now();
    }

    fn ended(&self) -> bool {
        *self.stop.borrow()
    }

    /// Ends the stream once; the tasks stop and drop their socket halves.
    fn finish(&self, end: PumpEnd) {
        if self.stop.send_replace(true) {
            return;
        }
        let f = self.on_end.lock().unwrap().take();
        if let Some(f) = f {
            f(end);
        }
    }

    fn reset_local(&self, reason: &str) {
        if self.ended() {
            return;
        }
        self.sink.send_frame(reset_frame(self.id, reason));
        self.finish(PumpEnd::Reset {
            reason: reason.to_owned(),
            local: true,
        });
    }

    fn maybe_closed(&self) {
        if self.read_done.load(Ordering::SeqCst) && self.write_done.load(Ordering::SeqCst) {
            self.finish(PumpEnd::Closed);
        }
    }
}

impl Pump {
    /// Wraps `tcp` as stream `id`, counting on `stats`. The writer and
    /// the watchdog run at once; the reader waits for [`Pump::start`].
    /// `on_end` is called once.
    pub fn new(
        id: u64,
        tcp: TcpStream,
        sink: Arc<dyn FrameSink>,
        opts: PumpOptions,
        stats: Arc<PumpStats>,
        on_end: impl FnOnce(PumpEnd) + Send + 'static,
    ) -> Pump {
        let _ = tcp.set_nodelay(true);
        let (rd, wr) = tcp.into_split();
        Pump::with_io(id, rd, wr, sink, opts, stats, on_end)
    }

    /// [`Pump::new`] over any byte source and sink: `rd` is read into
    /// `DATA` (its end is the stream's `EOF`), the peer's `DATA` is written
    /// to `wr` (shut down on the peer's `EOF`). An upload is a file read
    /// on one end and a file written on the other (`attachment.write`).
    pub fn with_io<R, W>(
        id: u64,
        rd: R,
        wr: W,
        sink: Arc<dyn FrameSink>,
        opts: PumpOptions,
        stats: Arc<PumpStats>,
        on_end: impl FnOnce(PumpEnd) + Send + 'static,
    ) -> Pump
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let (start, _) = watch::channel(false);
        let (stop, _) = watch::channel(false);
        let sh = Arc::new(Shared {
            id,
            opts,
            sink,
            credit: Mutex::new(opts.window),
            credit_changed: Notify::new(),
            outstanding: AtomicU64::new(0),
            inbound: tx,
            last_active: Mutex::new(Instant::now()),
            start,
            stop,
            read_done: AtomicBool::new(false),
            write_done: AtomicBool::new(false),
            peer_eof: AtomicBool::new(false),
            on_end: Mutex::new(Some(Box::new(on_end))),
            stats,
        });
        tokio::spawn(read_loop(sh.clone(), rd));
        tokio::spawn(write_loop(sh.clone(), wr, rx));
        tokio::spawn(idle_loop(sh.clone()));
        Pump { sh }
    }

    pub fn id(&self) -> u64 {
        self.sh.id
    }

    pub fn stats(&self) -> Arc<PumpStats> {
        self.sh.stats.clone()
    }

    /// Starts reading the socket.
    pub fn start(&self) {
        self.sh.start.send_replace(true);
    }

    pub fn is_ended(&self) -> bool {
        self.sh.ended()
    }

    /// A frame of this stream from the peer (never blocks).
    pub fn on_frame(&self, f: &StreamFrame<'_>) {
        let sh = &self.sh;
        if sh.ended() {
            return;
        }
        match f.kind {
            FrameKind::Data => {
                if sh.peer_eof.load(Ordering::SeqCst) {
                    return;
                }
                let n = f.body.len() as u64;
                let o = sh.outstanding.fetch_add(n, Ordering::SeqCst) + n;
                if o > u64::from(sh.opts.window) {
                    sh.reset_local("flow_control");
                    return;
                }
                let _ = sh.inbound.send(In::Data(f.body.to_vec()));
            }
            FrameKind::Ack => {
                if let Some(n) = f.ack() {
                    let mut c = sh.credit.lock().unwrap();
                    *c = c.saturating_add(n).min(sh.opts.window);
                    drop(c);
                    sh.credit_changed.notify_one();
                }
            }
            FrameKind::Eof => {
                if !sh.peer_eof.swap(true, Ordering::SeqCst) {
                    let _ = sh.inbound.send(In::Eof);
                }
            }
            FrameKind::Reset => sh.finish(PumpEnd::Reset {
                reason: f.reason().to_owned(),
                local: false,
            }),
        }
    }

    /// Gives up the stream: `RESET` to the peer, the socket is closed.
    pub fn reset(&self, reason: &str) {
        self.sh.reset_local(reason);
    }

    /// The connection that carried the stream is gone: the socket is
    /// closed, nothing is sent.
    pub fn peer_gone(&self, reason: &str) {
        self.sh.finish(PumpEnd::Reset {
            reason: reason.to_owned(),
            local: false,
        });
    }
}

async fn read_loop<R: AsyncRead + Unpin>(sh: Arc<Shared>, mut rd: R) {
    let mut stop = sh.stop.subscribe();
    let mut start = sh.start.subscribe();
    tokio::select! {
        r = start.wait_for(|s| *s) => if r.is_err() { return },
        _ = stop.wait_for(|s| *s) => return,
    }
    let mut buf = vec![0u8; sh.opts.chunk];
    loop {
        let credit = loop {
            let c = *sh.credit.lock().unwrap();
            if c > 0 {
                break c;
            }
            tokio::select! {
                _ = sh.credit_changed.notified() => {}
                _ = stop.wait_for(|s| *s) => return,
            }
        };
        let want = (credit as usize).min(buf.len());
        let r = tokio::select! {
            r = rd.read(&mut buf[..want]) => r,
            _ = stop.wait_for(|s| *s) => return,
        };
        match r {
            Ok(0) => {
                if !sh.sink.send_frame(eof_frame(sh.id)) {
                    sh.finish(PumpEnd::Reset {
                        reason: "connection_lost".into(),
                        local: false,
                    });
                    return;
                }
                sh.read_done.store(true, Ordering::SeqCst);
                sh.maybe_closed();
                return;
            }
            Ok(n) => {
                {
                    let mut c = sh.credit.lock().unwrap();
                    *c -= n as u32;
                }
                sh.touch();
                sh.stats.sent.fetch_add(n as u64, Ordering::Relaxed);
                if !sh.sink.send_frame(data_frame(sh.id, &buf[..n])) {
                    sh.finish(PumpEnd::Reset {
                        reason: "connection_lost".into(),
                        local: false,
                    });
                    return;
                }
            }
            Err(_) => {
                sh.reset_local("connection_reset");
                return;
            }
        }
    }
}

async fn write_loop<W: AsyncWrite + Unpin>(
    sh: Arc<Shared>,
    mut wr: W,
    mut rx: mpsc::UnboundedReceiver<In>,
) {
    let mut stop = sh.stop.subscribe();
    let mut unacked: u32 = 0;
    loop {
        let m = tokio::select! {
            m = rx.recv() => m,
            _ = stop.wait_for(|s| *s) => return,
        };
        match m {
            Some(In::Data(b)) => {
                let r = tokio::select! {
                    r = wr.write_all(&b) => r,
                    _ = stop.wait_for(|s| *s) => return,
                };
                if r.is_err() {
                    sh.reset_local("connection_reset");
                    return;
                }
                let n = b.len() as u32;
                sh.touch();
                sh.stats.received.fetch_add(u64::from(n), Ordering::Relaxed);
                unacked += n;
                if unacked >= sh.opts.ack_every {
                    sh.outstanding
                        .fetch_sub(u64::from(unacked), Ordering::SeqCst);
                    sh.sink.send_frame(ack_frame(sh.id, unacked));
                    unacked = 0;
                }
            }
            Some(In::Eof) => {
                let _ = tokio::select! {
                    r = wr.shutdown() => r,
                    _ = stop.wait_for(|s| *s) => return,
                };
                sh.write_done.store(true, Ordering::SeqCst);
                sh.maybe_closed();
                // Keep the half until the stream ends (dropping it is fine
                // too: the write side is already shut down).
                let _ = stop.wait_for(|s| *s).await;
                return;
            }
            None => return,
        }
    }
}

async fn idle_loop(sh: Arc<Shared>) {
    let mut stop = sh.stop.subscribe();
    let idle = sh.opts.idle_timeout;
    loop {
        let since = sh.last_active.lock().unwrap().elapsed();
        if since >= idle {
            sh.reset_local("idle_timeout");
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(idle - since) => {}
            _ = stop.wait_for(|s| *s) => return,
        }
    }
}
