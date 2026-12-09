//! On-the-wire byte counters of a hub connection (the iPhone's network
//! debug capsule, docs/02-gateway/02.04 "Wire bytes and probes").
//!
//! [`Counted`] wraps the transport under TLS, so what it counts is what the
//! socket carries: TLS records (handshake included) on a direct route, the
//! bytes of a local socket, and on a relay route the relayed stream's
//! bytes, i.e. the inner TLS records without the WebSocket framing and the
//! relay connection's own TLS. Every byte is added to the connection's
//! counter (since it was dialled) and to its hub slot's (since the client
//! started, every connection and dial attempt of the slot). Counting is two
//! relaxed atomic adds per read or write: no task, no timer.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Bytes read (`rx`) and written (`tx`).
#[derive(Debug, Default)]
pub struct WireCount {
    rx: AtomicU64,
    tx: AtomicU64,
}

impl WireCount {
    pub fn new() -> Arc<WireCount> {
        Arc::new(WireCount::default())
    }

    /// `(rx, tx)`.
    pub fn get(&self) -> (u64, u64) {
        (
            self.rx.load(Ordering::Relaxed),
            self.tx.load(Ordering::Relaxed),
        )
    }

    fn add_rx(&self, n: usize) {
        self.rx.fetch_add(n as u64, Ordering::Relaxed);
    }

    fn add_tx(&self, n: usize) {
        self.tx.fetch_add(n as u64, Ordering::Relaxed);
    }
}

/// A transport whose bytes are counted on every counter it carries.
pub struct Counted<S> {
    io: S,
    counts: Vec<Arc<WireCount>>,
}

impl<S> Counted<S> {
    pub fn new(io: S, counts: Vec<Arc<WireCount>>) -> Counted<S> {
        Counted { io, counts }
    }

    pub fn get_ref(&self) -> &S {
        &self.io
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.io).poll_read(cx, buf);
        let n = buf.filled().len() - before;
        if n > 0 {
            for c in &self.counts {
                c.add_rx(n);
            }
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.io).poll_write(cx, data);
        if let Poll::Ready(Ok(n)) = &r {
            for c in &self.counts {
                c.add_tx(*n);
            }
        }
        r
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.io).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(n)) = &r {
            for c in &self.counts {
                c.add_tx(*n);
            }
        }
        r
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A fake transport (an in-memory pipe): every byte each way is counted
    /// once on the connection's counter and once on the slot's; a second
    /// connection of the slot adds to the slot only.
    #[tokio::test]
    async fn counts_every_byte_on_the_connection_and_the_slot() {
        let slot = WireCount::new();
        let conn = WireCount::new();
        let (a, mut peer) = tokio::io::duplex(4096);
        let mut c = Counted::new(a, vec![conn.clone(), slot.clone()]);
        c.write_all(&[7u8; 1000]).await.unwrap();
        let mut got = vec![0u8; 1000];
        peer.read_exact(&mut got).await.unwrap();
        peer.write_all(&[1u8; 300]).await.unwrap();
        let mut back = vec![0u8; 300];
        c.read_exact(&mut back).await.unwrap();
        assert_eq!(conn.get(), (300, 1000));
        assert_eq!(slot.get(), (300, 1000));
        // A later connection of the same slot.
        let conn2 = WireCount::new();
        let (b, mut peer2) = tokio::io::duplex(4096);
        let mut c2 = Counted::new(b, vec![conn2.clone(), slot.clone()]);
        c2.write_all(b"hello").await.unwrap();
        let mut h = [0u8; 5];
        peer2.read_exact(&mut h).await.unwrap();
        assert_eq!(conn2.get(), (0, 5));
        assert_eq!(slot.get(), (300, 1005));
        // Nothing moves, nothing is counted (no task, no timer).
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert_eq!(slot.get(), (300, 1005));
    }
}
