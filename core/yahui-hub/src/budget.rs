//! Bytes of forwarded data (`forward` stream `DATA`) the hub holds in its
//! queues, counted against caps per client connection and per hub.
//!
//! The windows bound one stream (one [`yahui_protocol::forward::WINDOW`]
//! per direction), not their sum: a client may hold
//! [`yahui_protocol::forward::STREAMS_PER_CLIENT_MAX`] streams. So every
//! `DATA` frame the hub queues (towards a client, or towards a source on a
//! client's behalf) is charged to that client's [`Budget`], whose parent is
//! the hub's; the charge is released when the frame has been written (or
//! dropped with its queue). A reader that has just queued a frame waits for
//! room before it reads the next one ([`Budget::room`]): the faster side
//! is no longer read until the slower one has caught up. No data is ever
//! dropped for this; a stream that makes no progress for its idle timeout
//! is reset by its ends, as without the caps.
//!
//! Every reader overshoots a cap by at most the one frame it read last
//! ([`yahui_protocol::forward::CHUNK_MAX`] plus the header).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

/// A byte budget with an optional parent (a client's, under the hub's).
#[derive(Debug)]
pub struct Budget {
    held: AtomicUsize,
    cap: usize,
    notify: Notify,
    parent: Option<Arc<Budget>>,
}

impl Budget {
    pub fn new(cap: usize, parent: Option<Arc<Budget>>) -> Arc<Budget> {
        Arc::new(Budget {
            held: AtomicUsize::new(0),
            cap,
            notify: Notify::new(),
            parent,
        })
    }

    /// Bytes held now.
    pub fn held(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Charges `n` bytes to this budget and its parents until the returned
    /// guard is dropped.
    pub fn charge(self: &Arc<Self>, n: usize) -> Held {
        let mut b = Some(self);
        while let Some(x) = b {
            x.held.fetch_add(n, Ordering::SeqCst);
            b = x.parent.as_ref();
        }
        Held {
            budget: self.clone(),
            n,
        }
    }

    /// The first budget of the chain that is at or over its cap.
    fn over(&self) -> Option<&Budget> {
        let mut b = Some(self);
        while let Some(x) = b {
            if x.held() >= x.cap {
                return Some(x);
            }
            b = x.parent.as_deref();
        }
        None
    }

    /// Whether this budget or a parent is at or over its cap.
    pub fn full(&self) -> bool {
        self.over().is_some()
    }

    /// Waits until this budget and every parent are below their caps.
    pub async fn room(&self) {
        loop {
            let Some(x) = self.over() else { return };
            let n = x.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if x.held() < x.cap {
                continue;
            }
            n.await;
        }
    }

    fn release(&self, n: usize) {
        let mut b = Some(self);
        while let Some(x) = b {
            x.held.fetch_sub(n, Ordering::SeqCst);
            x.notify.notify_waiters();
            b = x.parent.as_deref();
        }
    }
}

/// Bytes charged to a [`Budget`]; released on drop.
#[derive(Debug)]
pub struct Held {
    budget: Arc<Budget>,
    n: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.budget.release(self.n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn charges_reach_the_parent_and_room_waits_for_both() {
        let hub = Budget::new(100, None);
        let a = Budget::new(60, Some(hub.clone()));
        let b = Budget::new(60, Some(hub.clone()));
        let h1 = a.charge(60);
        assert!(a.full() && !b.full());
        assert_eq!(hub.held(), 60);
        let h2 = b.charge(40);
        assert!(b.full(), "the hub's cap is reached");
        // `b` waits for the hub; releasing `a`'s bytes makes room.
        let w = tokio::spawn({
            let b = b.clone();
            async move { b.room().await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!w.is_finished());
        drop(h1);
        tokio::time::timeout(Duration::from_secs(1), w)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((a.held(), hub.held()), (0, 40));
        drop(h2);
        assert_eq!(hub.held(), 0);
        a.room().await;
    }
}
