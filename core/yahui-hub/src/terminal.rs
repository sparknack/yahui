//! Terminal views on the hub hop (arch §5.5, §11.2–11.4).
//!
//! # Routing
//!
//! `terminal.view.open` carries `machine_id` and is forwarded like any routed
//! request; when its result arrives the hub records the `view_id` (globally
//! unique, never rewritten) for the client connection and the link it came
//! through. `terminal.view.send` / `close` are routed by that record only; a
//! view of another client connection is answered as if it did not exist
//! (`view_not_found`, like the source). `terminal.view.event` notifications
//! are forwarded byte for byte to the owning client through the view's own
//! queue ([`ViewQueue`]), never through the connection's catalog/response
//! queue.
//!
//! # Slow consumers on the hub → client hop
//!
//! The link reader never waits for a client: it classifies each notification
//! and pushes it into the view's queue, which applies the same per-view rules
//! as the source's channel (`yahui-source/src/view.rs`), at notification
//! granularity (each source notification carries one event, except the
//! first one of a view and of a new epoch):
//!
//! - **Full frames.** A `full` output for terminal T replaces every unsent
//!   output of T (its older `full` and the `append` bytes after it) back to
//!   the nearest ordered item; outputs of other terminals and `input_mode`
//!   are skipped over. Replacement never crosses an ordered item (effects,
//!   membership, state, errors, unknown events, `reset`), exactly like the
//!   source's segments. The surviving notification keeps its own place and
//!   `sequence`, so sequences stay increasing (with gaps, which clients
//!   accept). Under the total bound ([`TermLimits::max_frame_bytes`]) every
//!   older unsent output of T is dropped even across ordered items (the
//!   source's rule); if that is not enough the view is closed.
//! - **Appended bytes** are kept in order, bounded per terminal
//!   ([`TermLimits::max_stream_bytes`]). The protocol gives the hub no way to
//!   ask the source for a repaint (`terminal.view.send` inputs are the client's;
//!   a hub-made `resize` or `focus` would change shared geometry and focus,
//!   §11.3, and still promise no repaint), and dropping appended bytes would
//!   corrupt the client's emulator silently. So on overflow the hub closes
//!   the view explicitly: queued outputs are dropped, queued ordered items
//!   are kept, and a final `error {code: "event_overflow"}` with
//!   `closed: true` follows; the source view is closed. The client reopens
//!   and gets a fresh `full` frame (a reopen is the repaint).
//! - **Ordered items** are a FIFO bounded by count and bytes
//!   ([`TermLimits::max_ordered`], [`TermLimits::max_ordered_bytes`]); overflow
//!   closes the view the same way. A notification with `reset: true` drops
//!   the unsent outputs before it (they belong to the old epoch).
//! - **Writer.** The client writer writes all queued responses and catalog
//!   notifications, then at most one terminal notification (round robin over
//!   the views), then looks again. Terminal traffic therefore delays other
//!   traffic of that client by at most one notification (≤ the 4 MiB frame),
//!   and a stalled client never slows the link reader, other clients or the
//!   source.
//!
//! The hub keeps no baseline and no history: a queue holds only what is not
//! written yet.

use crate::io::OutQueue;
use crate::link::LinkConn;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use yahui_protocol::methods::TERMINAL_VIEW_EVENT;
use yahui_protocol::terminal::MAX_VIEWS_PER_CONNECTION;

/// Bounds of one view queue on the hub (bytes are notification bytes).
#[derive(Debug, Clone)]
pub struct TermLimits {
    /// Ordered notifications waiting at once.
    pub max_ordered: usize,
    /// Bytes of queued ordered notifications.
    pub max_ordered_bytes: usize,
    /// Bytes of queued `append` notifications per terminal.
    pub max_stream_bytes: usize,
    /// Bytes of queued output notifications of the view.
    pub max_frame_bytes: usize,
    /// Views per client connection (arch §11.3: eight).
    pub max_views: usize,
}

impl Default for TermLimits {
    fn default() -> Self {
        TermLimits {
            max_ordered: 256,
            // The source bounds effects at 2 MiB raw; JSON adds a little.
            max_ordered_bytes: 4 * 1024 * 1024,
            // The source bounds pending stream bytes at 1 MiB raw per
            // terminal; base64 makes that about 1.4 MiB of notifications.
            max_stream_bytes: 2 * 1024 * 1024,
            max_frame_bytes: 16 * 1024 * 1024,
            max_views: MAX_VIEWS_PER_CONNECTION,
        }
    }
}

/// How a notification may be treated by the queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Only `full` output of one terminal: replaceable.
    Full(String),
    /// Only `append` output of one terminal: ordered per terminal.
    Append(String),
    /// Only `input_mode` events: latest-value, not a barrier.
    InputMode,
    /// Anything else: an ordered barrier.
    Ordered,
    /// `closed: true`: the last notification of the view.
    Final,
}

/// Classifies `terminal.view.event` params without decoding frame data.
pub fn classify(params: &Value) -> Kind {
    if params.get("closed").and_then(Value::as_bool) == Some(true) {
        return Kind::Final;
    }
    if params.get("reset").and_then(Value::as_bool) == Some(true) {
        return Kind::Ordered;
    }
    let Some(events) = params.get("events").and_then(Value::as_array) else {
        return Kind::Ordered;
    };
    let mut kind: Option<Kind> = None;
    for e in events {
        let k = match e.get("type").and_then(Value::as_str) {
            Some("output") => {
                let Some(t) = e.get("terminal_id").and_then(Value::as_str) else {
                    return Kind::Ordered;
                };
                match e.get("kind").map(|k| k.as_str()) {
                    None | Some(Some("full")) => Kind::Full(t.to_owned()),
                    Some(Some("append")) => Kind::Append(t.to_owned()),
                    _ => return Kind::Ordered,
                }
            }
            Some("input_mode") => Kind::InputMode,
            _ => return Kind::Ordered,
        };
        match &kind {
            None => kind = Some(k),
            Some(prev) if *prev == k => {}
            Some(_) => return Kind::Ordered,
        }
    }
    kind.unwrap_or(Kind::Ordered)
}

struct Item {
    bytes: Vec<u8>,
    kind: Kind,
}

impl Item {
    fn terminal(&self) -> Option<&str> {
        match &self.kind {
            Kind::Full(t) | Kind::Append(t) => Some(t),
            _ => None,
        }
    }
    fn is_output(&self) -> bool {
        matches!(self.kind, Kind::Full(_) | Kind::Append(_))
    }
}

#[derive(Default)]
struct QInner {
    items: VecDeque<Item>,
    ordered: usize,
    ordered_bytes: usize,
    frame_bytes: usize,
    append_bytes: HashMap<String, usize>,
    last_seq: u64,
    epoch: String,
    /// No more pushes (a final notification is queued or the view was cancelled).
    closed: bool,
    /// The final notification was taken, or the view was cancelled.
    finished: bool,
    stats: QueueStats,
}

/// Counters, for logs and tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueStats {
    pub pushed: u64,
    pub replaced: u64,
    pub written: u64,
}

/// What a push did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    Queued,
    /// The view was already closed or cancelled; dropped.
    Dropped,
    /// The source ended the view (`closed: true`); stop routing it.
    Final,
    /// The hub closed the view now (`code`); stop routing it and close it on
    /// the source.
    ClosedByHub(String),
}

/// The per-view queue on the hub → client hop. See the module docs.
pub struct ViewQueue {
    pub view_id: String,
    limits: TermLimits,
    inner: Mutex<QInner>,
    out: Arc<OutQueue>,
}

impl ViewQueue {
    pub fn new(view_id: String, epoch: String, limits: TermLimits, out: Arc<OutQueue>) -> Self {
        ViewQueue {
            view_id,
            limits,
            inner: Mutex::new(QInner {
                epoch,
                ..QInner::default()
            }),
            out,
        }
    }

    fn remove_at(q: &mut QInner, i: usize) -> Item {
        let it = q.items.remove(i).expect("index in range");
        Self::account_out(q, &it);
        it
    }

    fn account_out(q: &mut QInner, it: &Item) {
        let n = it.bytes.len();
        match &it.kind {
            Kind::Full(_) => q.frame_bytes -= n,
            Kind::Append(t) => {
                q.frame_bytes -= n;
                if let Some(b) = q.append_bytes.get_mut(t) {
                    *b -= n;
                    if *b == 0 {
                        q.append_bytes.remove(t);
                    }
                }
            }
            Kind::Ordered | Kind::InputMode => {
                q.ordered -= 1;
                q.ordered_bytes -= n;
            }
            Kind::Final => {}
        }
    }

    /// Removes every unsent output of `t` (all of the queue).
    fn drop_terminal(q: &mut QInner, t: &str) -> u64 {
        let mut n = 0;
        let mut i = 0;
        while i < q.items.len() {
            if q.items[i].terminal() == Some(t) {
                Self::remove_at(q, i);
                n += 1;
            } else {
                i += 1;
            }
        }
        n
    }

    /// Queues the final notification the hub makes (`code`). Outputs are
    /// dropped when `drop_outputs`; ordered items stay.
    fn close_locked(&self, q: &mut QInner, code: &str, message: &str, drop_outputs: bool) {
        if q.closed {
            return;
        }
        if drop_outputs {
            let mut i = 0;
            while i < q.items.len() {
                if q.items[i].is_output() {
                    Self::remove_at(q, i);
                } else {
                    i += 1;
                }
            }
        }
        q.last_seq += 1;
        let bytes = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "method": TERMINAL_VIEW_EVENT,
            "params": {
                "view_id": self.view_id,
                "sequence": q.last_seq.to_string(),
                "source_epoch": q.epoch,
                "reset": false,
                "events": [{"type": "error", "message": message, "code": code}],
                "closed": true,
            }
        }))
        .expect("serializes");
        q.items.push_back(Item {
            bytes,
            kind: Kind::Final,
        });
        q.closed = true;
    }

    /// Pushes one `terminal.view.event` (its params and the raw frame bytes).
    pub fn push(&self, params: &Value, bytes: Vec<u8>) -> Pushed {
        let r = self.push_locked(params, bytes);
        if r != Pushed::Dropped {
            self.out.wake();
        }
        r
    }

    fn push_locked(&self, params: &Value, bytes: Vec<u8>) -> Pushed {
        let l = &self.limits;
        let mut q = self.inner.lock().unwrap();
        if q.closed {
            return Pushed::Dropped;
        }
        if let Some(s) = params
            .get("sequence")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<u64>().ok())
        {
            q.last_seq = q.last_seq.max(s);
        }
        if let Some(e) = params.get("source_epoch").and_then(Value::as_str) {
            if e != q.epoch {
                q.epoch = e.to_owned();
            }
        }
        q.stats.pushed += 1;
        let kind = classify(params);
        let size = bytes.len();
        let overflow = |q: &mut QInner, what: &str| {
            let msg = format!(
                "the client did not keep up with this view ({what}); reopen the view for a fresh frame"
            );
            self.close_locked(q, "event_overflow", &msg, true);
            Pushed::ClosedByHub("event_overflow".into())
        };
        match &kind {
            Kind::Final => {
                q.items.push_back(Item { bytes, kind });
                q.closed = true;
                Pushed::Final
            }
            Kind::Full(t) => {
                // Replace unsent outputs of t back to the nearest ordered item.
                let mut i = q.items.len();
                while i > 0 {
                    i -= 1;
                    let it = &q.items[i];
                    if it.terminal() == Some(t.as_str()) {
                        Self::remove_at(&mut q, i);
                        q.stats.replaced += 1;
                    } else if matches!(it.kind, Kind::Ordered | Kind::Final) {
                        break;
                    }
                }
                if q.frame_bytes + size > l.max_frame_bytes {
                    let n = Self::drop_terminal(&mut q, t);
                    q.stats.replaced += n;
                    if q.frame_bytes + size > l.max_frame_bytes {
                        return overflow(&mut q, "frame backlog");
                    }
                }
                q.frame_bytes += size;
                q.items.push_back(Item { bytes, kind });
                Pushed::Queued
            }
            Kind::Append(t) => {
                let pending = q.append_bytes.get(t).copied().unwrap_or(0);
                if pending + size > l.max_stream_bytes || q.frame_bytes + size > l.max_frame_bytes {
                    return overflow(&mut q, "terminal stream backlog");
                }
                *q.append_bytes.entry(t.clone()).or_default() += size;
                q.frame_bytes += size;
                q.items.push_back(Item { bytes, kind });
                Pushed::Queued
            }
            Kind::Ordered | Kind::InputMode => {
                if q.ordered + 1 > l.max_ordered || q.ordered_bytes + size > l.max_ordered_bytes {
                    return overflow(&mut q, "ordered events");
                }
                if params.get("reset").and_then(Value::as_bool) == Some(true) {
                    // Outputs before a reset belong to the old epoch.
                    let mut i = 0;
                    while i < q.items.len() {
                        if q.items[i].is_output() {
                            Self::remove_at(&mut q, i);
                            q.stats.replaced += 1;
                        } else {
                            i += 1;
                        }
                    }
                }
                q.ordered += 1;
                q.ordered_bytes += size;
                q.items.push_back(Item { bytes, kind });
                Pushed::Queued
            }
        }
    }

    /// Ends the view from the hub's side with a final notification (`code`,
    /// e.g. `runtime_offline` on link loss). Queued items are still written.
    pub fn close(&self, code: &str, message: &str) {
        let mut q = self.inner.lock().unwrap();
        self.close_locked(&mut q, code, message, false);
        drop(q);
        self.out.wake();
    }

    /// Ends the view at once (link loss): queued outputs are dropped and the
    /// ordered items plus the final notification (`code`) are returned, to
    /// be queued on the connection's own queue so that they reach the client
    /// before anything the hub says afterwards (e.g. the machine going
    /// offline in `machines.watch`). The queue is finished afterwards.
    pub fn take_final(&self, code: &str, message: &str) -> Vec<Vec<u8>> {
        let mut q = self.inner.lock().unwrap();
        if q.finished {
            return Vec::new();
        }
        self.close_locked(&mut q, code, message, true);
        let items: Vec<Vec<u8>> = q.items.drain(..).map(|i| i.bytes).collect();
        q.ordered = 0;
        q.ordered_bytes = 0;
        q.frame_bytes = 0;
        q.append_bytes.clear();
        q.finished = true;
        items
    }

    /// The client closed the view or went away: nothing more is written.
    pub fn cancel(&self) {
        let mut q = self.inner.lock().unwrap();
        q.items.clear();
        q.closed = true;
        q.finished = true;
    }

    /// Takes the next notification; `bool` is true for the view's last one.
    pub fn pop(&self) -> Option<(Vec<u8>, bool)> {
        let mut q = self.inner.lock().unwrap();
        if q.finished {
            return None;
        }
        let it = q.items.pop_front()?;
        Self::account_out(&mut q, &it);
        q.stats.written += 1;
        let last = it.kind == Kind::Final;
        if last {
            q.finished = true;
        }
        Some((it.bytes, last))
    }

    /// No more notifications are accepted (closing or closed).
    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap().closed
    }

    pub fn is_finished(&self) -> bool {
        self.inner.lock().unwrap().finished
    }

    pub fn stats(&self) -> QueueStats {
        self.inner.lock().unwrap().stats.clone()
    }
}

/// One view of a client connection.
pub struct ClientView {
    pub link: Weak<LinkConn>,
    pub queue: Arc<ViewQueue>,
}

#[derive(Default)]
struct CvInner {
    views: Vec<(String, ClientView)>,
    /// `terminal.view.open` requests forwarded and not answered yet.
    opening: usize,
    /// The connection is gone: no new views.
    closed: bool,
}

/// The views of one client connection, shared with its writer.
#[derive(Default)]
pub struct ClientViews {
    inner: Mutex<CvInner>,
    next: AtomicUsize,
}

/// Why a view slot was not reserved.
pub enum Reserve {
    Ok,
    Limit,
    Closed,
}

impl ClientViews {
    /// Reserves a slot for an open in progress (the per-connection bound
    /// counts opens in progress and views not yet closed).
    pub fn reserve(&self, max: usize) -> Reserve {
        let mut v = self.inner.lock().unwrap();
        if v.closed {
            return Reserve::Closed;
        }
        let live = v.views.iter().filter(|(_, x)| !x.queue.is_closed()).count();
        if live + v.opening >= max {
            return Reserve::Limit;
        }
        v.opening += 1;
        Reserve::Ok
    }

    /// An open finished without a view.
    pub fn unreserve(&self) {
        let mut v = self.inner.lock().unwrap();
        v.opening = v.opening.saturating_sub(1);
    }

    /// An open succeeded: the slot becomes the view. False when the
    /// connection is gone (the caller closes the view on the source).
    pub fn add(&self, view_id: String, view: ClientView) -> bool {
        let mut v = self.inner.lock().unwrap();
        v.opening = v.opening.saturating_sub(1);
        if v.closed {
            return false;
        }
        v.views.push((view_id, view));
        true
    }

    /// The view's queue and link, if this connection holds `view_id`.
    pub fn get(&self, view_id: &str) -> Option<(Arc<ViewQueue>, Weak<LinkConn>)> {
        let v = self.inner.lock().unwrap();
        v.views
            .iter()
            .find(|(s, _)| s == view_id)
            .map(|(_, x)| (x.queue.clone(), x.link.clone()))
    }

    /// Forgets a view without touching its queue.
    pub fn forget(&self, view_id: &str) {
        let mut v = self.inner.lock().unwrap();
        v.views.retain(|(s, _)| s != view_id);
    }

    /// Forgets a view (the client closed it); its queue is cancelled.
    pub fn remove(&self, view_id: &str) -> Option<ClientView> {
        let mut v = self.inner.lock().unwrap();
        let i = v.views.iter().position(|(s, _)| s == view_id)?;
        let (_, view) = v.views.remove(i);
        view.queue.cancel();
        Some(view)
    }

    /// The connection is gone: every view, cancelled.
    pub fn close_all(&self) -> Vec<(String, ClientView)> {
        let mut v = self.inner.lock().unwrap();
        v.closed = true;
        let all = std::mem::take(&mut v.views);
        for (_, x) in &all {
            x.queue.cancel();
        }
        all
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().views.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// One notification of some view (round robin), for the writer. A view
    /// whose last notification is taken is forgotten.
    pub fn pop_one(&self) -> Option<Vec<u8>> {
        let queues: Vec<Arc<ViewQueue>> = {
            let v = self.inner.lock().unwrap();
            v.views.iter().map(|(_, x)| x.queue.clone()).collect()
        };
        if queues.is_empty() {
            return None;
        }
        let start = self.next.fetch_add(1, Ordering::Relaxed);
        for k in 0..queues.len() {
            let q = &queues[(start + k) % queues.len()];
            if let Some((bytes, last)) = q.pop() {
                if last {
                    let mut v = self.inner.lock().unwrap();
                    v.views.retain(|(_, x)| !Arc::ptr_eq(&x.queue, q));
                }
                return Some(bytes);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(seq: u64, events: Value) -> (Value, Vec<u8>) {
        let p = json!({"view_id": "tv_x", "sequence": seq.to_string(),
                       "source_epoch": "e1", "reset": false, "events": events});
        let b = serde_json::to_vec(&p).unwrap();
        (p, b)
    }

    fn full(seq: u64, t: &str) -> (Value, Vec<u8>) {
        note(
            seq,
            json!([{"type": "output", "terminal_id": t, "kind": "full", "data": "AAAA"}]),
        )
    }

    fn append(seq: u64, t: &str, n: usize) -> (Value, Vec<u8>) {
        note(
            seq,
            json!([{"type": "output", "terminal_id": t, "kind": "append", "data": "A".repeat(n)}]),
        )
    }

    fn bell(seq: u64) -> (Value, Vec<u8>) {
        note(
            seq,
            json!([{"type": "optional", "kind": "bell", "count": 1}]),
        )
    }

    fn q(limits: TermLimits) -> ViewQueue {
        ViewQueue::new(
            "tv_x".into(),
            "e1".into(),
            limits,
            Arc::new(OutQueue::new(1 << 20)),
        )
    }

    fn push(q: &ViewQueue, n: (Value, Vec<u8>)) -> Pushed {
        q.push(&n.0, n.1)
    }

    fn drain(q: &ViewQueue) -> Vec<(u64, Value)> {
        std::iter::from_fn(|| q.pop())
            .map(|(b, _)| {
                let v: Value = serde_json::from_slice(&b).unwrap();
                let seq = v["sequence"].as_str().or(v["params"]["sequence"].as_str());
                (seq.unwrap().parse().unwrap(), v)
            })
            .collect()
    }

    fn seqs(q: &ViewQueue) -> Vec<u64> {
        drain(q).into_iter().map(|(s, _)| s).collect()
    }

    #[test]
    fn classification() {
        assert_eq!(classify(&full(1, "a").0), Kind::Full("a".into()));
        assert_eq!(classify(&append(1, "a", 3).0), Kind::Append("a".into()));
        assert_eq!(classify(&bell(1).0), Kind::Ordered);
        // Missing kind = full; unknown kind = barrier.
        let p = note(
            1,
            json!([{"type": "output", "terminal_id": "a", "data": ""}]),
        )
        .0;
        assert_eq!(classify(&p), Kind::Full("a".into()));
        let p = note(
            1,
            json!([{"type": "output", "terminal_id": "a", "kind": "delta", "data": ""}]),
        )
        .0;
        assert_eq!(classify(&p), Kind::Ordered);
        let mut p = full(1, "a").0;
        p["reset"] = json!(true);
        assert_eq!(classify(&p), Kind::Ordered);
        p["closed"] = json!(true);
        assert_eq!(classify(&p), Kind::Final);
        let p = note(1, json!([{"type": "input_mode", "mouse": true}])).0;
        assert_eq!(classify(&p), Kind::InputMode);
        let p = note(
            1,
            json!([{"type": "view", "terminals": []}, {"type": "state", "connected": true}]),
        )
        .0;
        assert_eq!(classify(&p), Kind::Ordered);
    }

    #[test]
    fn full_frames_replace_within_a_segment_and_keep_sequence_order() {
        let v = q(TermLimits::default());
        push(&v, full(1, "a"));
        push(&v, full(2, "b"));
        push(&v, full(3, "a"));
        push(&v, bell(4));
        push(&v, full(5, "a"));
        push(&v, note(6, json!([{"type": "input_mode", "mouse": true}])));
        push(&v, full(7, "a"));
        assert_eq!(seqs(&v), vec![2, 3, 4, 6, 7]);
        assert_eq!(v.stats().replaced, 2);
    }

    #[test]
    fn a_full_frame_supersedes_unsent_appends_of_its_terminal() {
        let v = q(TermLimits::default());
        push(&v, full(1, "a"));
        push(&v, append(2, "a", 4));
        push(&v, append(3, "b", 4));
        push(&v, append(4, "a", 4));
        push(&v, full(5, "a"));
        push(&v, append(6, "a", 4));
        assert_eq!(seqs(&v), vec![3, 5, 6]);
    }

    #[test]
    fn stream_overflow_closes_the_view_and_keeps_ordered_items() {
        let unit = append(2, "a", 200).1.len();
        let v = q(TermLimits {
            max_stream_bytes: 2 * unit + 10,
            ..TermLimits::default()
        });
        push(&v, full(1, "a"));
        push(&v, append(2, "a", 200));
        push(&v, bell(3));
        assert_eq!(push(&v, append(4, "a", 200)), Pushed::Queued);
        assert_eq!(
            push(&v, append(5, "a", 300)),
            Pushed::ClosedByHub("event_overflow".into())
        );
        assert!(v.is_closed());
        assert_eq!(push(&v, full(6, "a")), Pushed::Dropped);
        let got = drain(&v);
        let s: Vec<u64> = got.iter().map(|(s, _)| *s).collect();
        assert_eq!(s, vec![3, 6]);
        let last = &got[1].1["params"];
        assert_eq!(last["closed"], true);
        assert_eq!(last["events"][0]["code"], "event_overflow");
        assert_eq!(last["source_epoch"], "e1");
        assert!(v.is_finished());
        assert!(v.pop().is_none());
    }

    #[test]
    fn ordered_overflow_closes_and_frame_bound_drops_across_barriers() {
        let v = q(TermLimits {
            max_ordered: 2,
            ..TermLimits::default()
        });
        push(&v, bell(1));
        push(&v, bell(2));
        assert!(matches!(push(&v, bell(3)), Pushed::ClosedByHub(_)));
        assert_eq!(seqs(&v), vec![1, 2, 4]);

        let one = full(1, "a").1.len();
        let v = q(TermLimits {
            max_frame_bytes: one * 2 + 10,
            ..TermLimits::default()
        });
        push(&v, full(1, "a"));
        push(&v, bell(2));
        push(&v, full(3, "b"));
        push(&v, bell(4));
        assert_eq!(push(&v, full(5, "a")), Pushed::Queued);
        assert_eq!(seqs(&v), vec![2, 3, 4, 5]);
    }

    #[test]
    fn reset_drops_old_outputs_and_final_ends_the_queue() {
        let v = q(TermLimits::default());
        push(&v, full(1, "a"));
        push(&v, append(2, "a", 3));
        let mut r = note(3, json!([{"type": "state", "connected": false}]));
        r.0["reset"] = json!(true);
        push(&v, r);
        push(&v, full(4, "a"));
        let mut f = note(
            5,
            json!([{"type": "error", "message": "x", "code": "target_gone"}]),
        );
        f.0["closed"] = json!(true);
        assert_eq!(push(&v, f), Pushed::Final);
        assert_eq!(push(&v, full(6, "a")), Pushed::Dropped);
        assert_eq!(seqs(&v), vec![3, 4, 5]);
    }

    #[test]
    fn hub_close_keeps_queued_items_and_cancel_drops_everything() {
        let v = q(TermLimits::default());
        push(&v, full(7, "a"));
        v.close("runtime_offline", "link lost");
        let got = drain(&v);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].0, 8);
        assert_eq!(got[1].1["params"]["events"][0]["code"], "runtime_offline");

        let v = q(TermLimits::default());
        push(&v, full(1, "a"));
        push(&v, bell(2));
        let items = v.take_final("runtime_offline", "lost");
        assert_eq!(items.len(), 2);
        let last: Value = serde_json::from_slice(&items[1]).unwrap();
        assert_eq!(last["params"]["sequence"], "3");
        assert!(v.pop().is_none() && v.is_finished());

        let v = q(TermLimits::default());
        push(&v, full(1, "a"));
        v.cancel();
        assert!(v.pop().is_none());
        assert_eq!(push(&v, full(2, "a")), Pushed::Dropped);
    }

    #[test]
    fn client_views_count_opens_and_live_views() {
        let cv = ClientViews::default();
        let out = Arc::new(OutQueue::new(1 << 20));
        for i in 0..2 {
            assert!(matches!(cv.reserve(3), Reserve::Ok));
            let queue = Arc::new(ViewQueue::new(
                format!("s{i}"),
                "e".into(),
                TermLimits::default(),
                out.clone(),
            ));
            assert!(cv.add(
                format!("s{i}"),
                ClientView {
                    link: Weak::new(),
                    queue
                }
            ));
        }
        assert!(matches!(cv.reserve(3), Reserve::Ok));
        assert!(matches!(cv.reserve(3), Reserve::Limit));
        cv.unreserve();
        // A closing view no longer counts.
        cv.get("s0").unwrap().0.close("x", "y");
        assert!(matches!(cv.reserve(3), Reserve::Ok));
        // Its final notification is written, then it is forgotten.
        assert!(cv.pop_one().is_some());
        assert_eq!(cv.len(), 1);
        assert!(cv.remove("s1").is_some());
        assert!(cv.pop_one().is_none());
        cv.close_all();
        assert!(matches!(cv.reserve(3), Reserve::Closed));
    }
}
