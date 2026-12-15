//! Media streams (`files.stream`, docs/01-overview/01.04-files.md "Media
//! streams"): one byte range of an audio or video file that `files.read`
//! called `media`, at the revision it gave, for the system player.
//!
//! [`Client::files_stream`] opens the range and returns a [`FileStream`]:
//! [`FileStream::next`] hands out the bytes in order as they arrive (at most
//! [`NEXT_MAX`] at a time), [`FileStream::cancel`] (or dropping it) ends the
//! stream on the machine (`RESET closed`). The bytes come as stream frames
//! into a pipe of [`PIPE_BYTES`]: a consumer that stops asking stops the
//! acknowledgements once the pipe is full, and the source stops reading the
//! file after its window, so at most `WINDOW` + [`PIPE_BYTES`] are on their
//! way or waiting. Nothing is written to disk.
//!
//! A cut (the connection lost, the machine's link lost, a stream idle for
//! an hour, the machine's route moved to another connection) is resumed at
//! the first byte not handed out yet, with the same revision, on the route
//! then selected (waiting [`ROUTE_WAIT`] for one), at most [`RESUME_TRIES`]
//! times. A file that changed is `revision_conflict`: refused at the open,
//! reset with `changed` by the source (it shrank), or an `EOF` before
//! `length` bytes. A client holds at most [`MEDIA_STREAMS_MAX`] streams
//! (`resource_limit`).

use crate::attachment::{RESUME_TRIES, ROUTE_WAIT};
use crate::client::Client;
use crate::conn::{CallError, Connection, REQUEST_TIMEOUT};
use crate::files::FilesError;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, DuplexStream};
use tokio::sync::{oneshot, watch};
use tracing::debug;
use yahui_protocol::error::{ApiError, ApiErrorCode, Retry};
use yahui_protocol::files::{FileScope, FilesStreamParams, FilesStreamResult, FILES_STREAM};
use yahui_protocol::forward::pump::{Pump, PumpEnd, PumpOptions, PumpStats};
use yahui_protocol::jsonrpc::RpcError;
use yahui_protocol::MachineId;

/// Media streams one client holds at once (opened and not yet ended,
/// cancelled or dropped).
pub const MEDIA_STREAMS_MAX: usize = 16;
/// The pipe between a stream's frames and [`FileStream::next`].
pub const PIPE_BYTES: usize = 256 * 1024;
/// Most bytes one [`FileStream::next`] hands out.
pub const NEXT_MAX: usize = 256 * 1024;
/// How often a stream that waits for bytes looks whether the machine's
/// route moved.
const ROUTE_CHECK: Duration = Duration::from_millis(500);
/// The pause before an open that was cut is tried again.
const RESUME_PAUSE: Duration = Duration::from_millis(200);

/// A business error as the machine would give it.
fn refused(code: ApiErrorCode, message: impl Into<String>, retry: Retry) -> FilesError {
    FilesError::Call(CallError::Rpc(RpcError::from(ApiError::new(
        code, message, retry,
    ))))
}

/// The file is no longer what the stream began with.
fn changed(message: impl Into<String>) -> FilesError {
    refused(ApiErrorCode::RevisionConflict, message, Retry::AfterResync)
}

/// A cut that did not heal: the machine is not reached now.
fn offline(message: impl Into<String>) -> FilesError {
    refused(ApiErrorCode::RuntimeOffline, message, Retry::Safe)
}

/// The reset reasons of a stream that was cut on its way, not refused.
fn is_cut(reason: &str) -> bool {
    matches!(reason, "connection_lost" | "runtime_offline" | "idle_timeout")
}

/// Why one open failed.
enum Cut {
    /// On the way (the connection, the machine's link, no answer): try again.
    Lost(FilesError),
    /// The machine's answer, or no route at all.
    Fatal(FilesError),
}

impl Cut {
    fn of(e: CallError) -> Cut {
        match &e {
            CallError::Closed => Cut::Lost(offline("the connection to the hub ended")),
            CallError::Timeout(d) => Cut::Lost(offline(format!(
                "{FILES_STREAM} was not answered within {} s",
                d.as_secs()
            ))),
            _ if e.code().as_deref() == Some(ApiErrorCode::RuntimeOffline.as_str()) => {
                Cut::Lost(FilesError::Call(e))
            }
            _ => Cut::Fatal(FilesError::Call(e)),
        }
    }
}

/// One of a client's [`MEDIA_STREAMS_MAX`] places, given back when dropped.
struct Slot(Client);

impl Slot {
    fn take(client: &Client) -> Option<Slot> {
        client
            .media_streams()
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MEDIA_STREAMS_MAX).then_some(n + 1)
            })
            .ok()
            .map(|_| Slot(client.clone()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.media_streams().fetch_sub(1, Ordering::SeqCst);
    }
}

/// The answer of a `files.stream` already written. Read it with
/// [`Answer::take`]; dropped unread, the stream the answer opens is reset
/// once the answer is there. Never before: until then the source may not
/// know the stream, and a hub forgets its route on the first `RESET`.
struct Answer {
    rx: oneshot::Receiver<Result<Value, CallError>>,
    pump: Pump,
    taken: bool,
}

impl Answer {
    fn ask(conn: &Connection, pump: &Pump, params: Value) -> Answer {
        let pending = conn.start_request(FILES_STREAM, params);
        let (tx, rx) = oneshot::channel();
        let p = pump.clone();
        tokio::spawn(async move {
            match pending.await {
                Ok(v) => {
                    if tx.send(Ok(v)).is_err() {
                        p.reset("closed");
                    }
                }
                Err(e) => {
                    // Not opened: nothing to tell the machine.
                    p.peer_gone("closed");
                    let _ = tx.send(Err(e));
                }
            }
        });
        Answer {
            rx,
            pump: pump.clone(),
            taken: false,
        }
    }

    async fn take(&mut self) -> Result<Value, CallError> {
        let r = (&mut self.rx).await.unwrap_or(Err(CallError::Closed));
        self.taken = true;
        r
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if self.taken {
            return;
        }
        // An answer that came before this point is reset here; a later one
        // by the task that waits for it.
        self.rx.close();
        if let Ok(Ok(_)) = self.rx.try_recv() {
            self.pump.reset("closed");
        }
    }
}

/// One `files.stream` on one connection.
struct Pass {
    conn: Arc<Connection>,
    pump: Pump,
    /// The stream's bytes, in order.
    pipe: DuplexStream,
    end: oneshot::Receiver<PumpEnd>,
    /// Reset here because the machine's route moved to another connection.
    moved: bool,
}

/// What a stream reads: one file at one revision, on one machine.
struct Range {
    client: Client,
    machine: MachineId,
    scope: FileScope,
    path: String,
    revision: String,
}

impl Range {
    /// The connection of the machine's route, waiting [`ROUTE_WAIT`] for one.
    async fn conn(&self) -> Result<Arc<Connection>, FilesError> {
        let deadline = tokio::time::Instant::now() + ROUTE_WAIT;
        loop {
            if let Some(c) = self.client.route_conn(&self.machine) {
                return Ok(c);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(FilesError::NoRoute(self.machine.clone()));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// One `files.stream` of `offset .. offset + length` on the route then
    /// selected. The pump is routed before the request leaves and started
    /// once it is answered.
    async fn open_once(
        &self,
        offset: u64,
        length: Option<u64>,
    ) -> Result<(Pass, FilesStreamResult), Cut> {
        let conn = self.conn().await.map_err(Cut::Fatal)?;
        let sid = conn.new_stream_id();
        let (into_pipe, pipe) = tokio::io::duplex(PIPE_BYTES);
        let (end_tx, end) = oneshot::channel();
        let weak = Arc::downgrade(&conn);
        // It sends no bytes: its `EOF` goes as soon as it starts.
        let pump = Pump::with_io(
            sid,
            tokio::io::empty(),
            into_pipe,
            conn.stream_sink(),
            PumpOptions::default(),
            Arc::new(PumpStats::default()),
            move |e| {
                if let Some(c) = weak.upgrade() {
                    c.remove_stream(sid);
                }
                let _ = end_tx.send(e);
            },
        );
        if !conn.add_stream(pump.clone()) {
            return Err(Cut::Lost(offline("the connection to the hub ended")));
        }
        let params = FilesStreamParams {
            machine_id: self.machine.clone(),
            scope: self.scope.clone(),
            path: self.path.clone(),
            revision: self.revision.clone(),
            offset,
            length,
            stream_id: sid,
        };
        let mut answer = Answer::ask(
            &conn,
            &pump,
            serde_json::to_value(&params).expect("serializes"),
        );
        let v = match tokio::time::timeout(REQUEST_TIMEOUT, answer.take()).await {
            Ok(r) => r.map_err(Cut::of)?,
            Err(_) => return Err(Cut::of(CallError::Timeout(REQUEST_TIMEOUT))),
        };
        let r: FilesStreamResult = match serde_json::from_value(v) {
            Ok(r) => r,
            Err(e) => {
                pump.reset("closed");
                return Err(Cut::Fatal(FilesError::Protocol(e.to_string())));
            }
        };
        if r.offset != offset || length.is_some_and(|l| r.length > l) {
            pump.reset("closed");
            return Err(Cut::Fatal(FilesError::Protocol(format!(
                "asked for {offset}+{length:?}, the stream carries {}+{}",
                r.offset, r.length
            ))));
        }
        pump.start();
        Ok((
            Pass {
                conn,
                pump,
                pipe,
                end,
                moved: false,
            },
            r,
        ))
    }

    /// [`Range::open_once`] until it opens, is refused, or `cuts` (the
    /// stream's count) passes [`RESUME_TRIES`].
    async fn open(
        &self,
        offset: u64,
        length: Option<u64>,
        cuts: &mut u32,
    ) -> Result<(Pass, FilesStreamResult), FilesError> {
        loop {
            match self.open_once(offset, length).await {
                Ok(p) => return Ok(p),
                Err(Cut::Fatal(e)) => return Err(e),
                Err(Cut::Lost(e)) => {
                    *cuts += 1;
                    if *cuts > RESUME_TRIES {
                        return Err(e);
                    }
                    debug!(machine = %self.machine, path = %self.path, error = %e, "media stream: opening again");
                    tokio::time::sleep(RESUME_PAUSE).await;
                }
            }
        }
    }
}

/// What [`FileStream::next`] works on.
struct Reading {
    pass: Option<Pass>,
    /// Cuts so far (resumes and opens tried again).
    cuts: u32,
    /// Ended (complete, failed or cancelled): `next` gives `None`.
    done: bool,
}

/// One byte range of a media file on its way (see the module docs).
/// Dropping it cancels it.
pub struct FileStream {
    range: Range,
    info: FilesStreamResult,
    /// Bytes handed out by `next`.
    delivered: AtomicU64,
    cancelled: watch::Sender<bool>,
    /// The pump of the latest pass, once answered (`cancel` resets it).
    pump: Mutex<Option<Pump>>,
    reading: tokio::sync::Mutex<Reading>,
    slot: Mutex<Option<Slot>>,
}

impl std::fmt::Debug for FileStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileStream")
            .field("path", &self.range.path)
            .field("offset", &self.info.offset)
            .field("length", &self.info.length)
            .field("delivered", &self.delivered())
            .finish()
    }
}

impl Drop for FileStream {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl FileStream {
    /// The first answer: where the range starts (`offset`) and how many
    /// bytes it has (`length`), the file's `size`, `mime` and `revision`.
    pub fn info(&self) -> &FilesStreamResult {
        &self.info
    }

    /// Bytes handed out so far.
    pub fn delivered(&self) -> u64 {
        self.delivered.load(Ordering::SeqCst)
    }

    /// Ends the stream: the machine stops reading (`RESET closed`), a
    /// waiting or later `next` gives `None`.
    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
        self.release();
    }

    /// Resets the pass on its way (nothing when it has ended) and gives the
    /// client's place back.
    fn release(&self) {
        if let Some(p) = self.pump.lock().unwrap().take() {
            p.reset("closed");
        }
        self.slot.lock().unwrap().take();
    }

    /// The next bytes of the range in order: what has arrived, at most
    /// [`NEXT_MAX`], waiting until something has. `None` once all of
    /// `info().length` has been handed out, and after `cancel`. An error
    /// ends the stream: `revision_conflict` (the file changed),
    /// `runtime_offline` (a cut that did not heal), `no_route`, or another
    /// reason the machine reset the stream with.
    pub async fn next(&self) -> Result<Option<Vec<u8>>, FilesError> {
        let mut cancel = self.cancelled.subscribe();
        let mut st = tokio::select! {
            st = self.reading.lock() => st,
            _ = cancel.wait_for(|c| *c) => return Ok(None),
        };
        let r = self.next_in(&mut st, &mut cancel).await;
        if !matches!(r, Ok(Some(_))) {
            st.done = true;
            st.pass = None;
            self.release();
        }
        r
    }

    async fn next_in(
        &self,
        st: &mut Reading,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Option<Vec<u8>>, FilesError> {
        let length = self.info.length;
        let mut buf = vec![0u8; NEXT_MAX];
        loop {
            if st.done || *cancel.borrow() {
                return Ok(None);
            }
            let delivered = self.delivered();
            let Some(pass) = st.pass.as_mut() else {
                // Cut: on from the first byte not handed out, at the same
                // revision.
                if delivered >= length {
                    return Ok(None);
                }
                let at = self.info.offset + delivered;
                let rest = length - delivered;
                let (pass, r) = tokio::select! {
                    r = self.range.open(at, Some(rest), &mut st.cuts) => r?,
                    _ = cancel.wait_for(|c| *c) => return Ok(None),
                };
                if r.length < rest {
                    pass.pump.reset("closed");
                    return Err(changed(format!(
                        "the file is shorter than when the stream began ({} of {rest} bytes left)",
                        r.length
                    )));
                }
                *self.pump.lock().unwrap() = Some(pass.pump.clone());
                if *cancel.borrow() {
                    pass.pump.reset("closed");
                    return Ok(None);
                }
                st.pass = Some(pass);
                continue;
            };
            if !pass.moved
                && self
                    .range
                    .client
                    .route_conn(&self.range.machine)
                    .is_some_and(|c| !Arc::ptr_eq(&c, &pass.conn))
            {
                // The route moved: what this pass has is handed out, then
                // the rest comes on the new route.
                debug!(machine = %self.range.machine, path = %self.range.path, "media stream: the route moved");
                pass.moved = true;
                pass.pump.reset("closed");
            }
            let n = tokio::select! {
                r = pass.pipe.read(&mut buf) => r.unwrap_or(0),
                _ = cancel.wait_for(|c| *c) => return Ok(None),
                _ = tokio::time::sleep(ROUTE_CHECK), if !pass.moved => continue,
            };
            if n > 0 {
                if delivered + n as u64 > length {
                    pass.pump.reset("closed");
                    return Err(FilesError::Protocol(format!(
                        "the stream carried more than its {length} bytes"
                    )));
                }
                self.delivered.fetch_add(n as u64, Ordering::SeqCst);
                return Ok(Some(buf[..n].to_vec()));
            }
            // The pipe is empty and closed: the pass has ended.
            let end = (&mut pass.end).await.unwrap_or(PumpEnd::Reset {
                reason: "closed".into(),
                local: true,
            });
            let moved = pass.moved;
            st.pass = None;
            match end {
                PumpEnd::Closed if delivered == length => return Ok(None),
                PumpEnd::Closed => {
                    return Err(changed(format!(
                        "the stream ended after {delivered} of its {length} bytes"
                    )))
                }
                PumpEnd::Reset { reason, .. } => {
                    if *cancel.borrow() {
                        return Ok(None);
                    }
                    if reason == "changed" {
                        return Err(changed("the file changed while it was streamed"));
                    }
                    if !moved && !is_cut(&reason) {
                        return Err(refused(
                            ApiErrorCode::from(reason.as_str()),
                            format!("the machine ended the stream: {reason}"),
                            Retry::Safe,
                        ));
                    }
                    st.cuts += 1;
                    if st.cuts > RESUME_TRIES {
                        return Err(offline(format!(
                            "the stream was cut {} times (last: {reason})",
                            st.cuts
                        )));
                    }
                    debug!(machine = %self.range.machine, path = %self.range.path, %reason, delivered, "media stream cut; resuming");
                }
            }
        }
    }
}

impl Client {
    /// `files.stream`: bytes `offset .. offset + length` (to the end
    /// without `length`) of a file `files.read` called `media`, at the
    /// `revision` it gave. Waits [`ROUTE_WAIT`] for a route; returns once
    /// the machine has opened the range ([`FileStream::info`]).
    pub async fn files_stream(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        revision: &str,
        offset: u64,
        length: Option<u64>,
    ) -> Result<FileStream, FilesError> {
        let Some(slot) = Slot::take(self) else {
            return Err(refused(
                ApiErrorCode::ResourceLimit,
                format!("a client holds at most {MEDIA_STREAMS_MAX} media streams"),
                Retry::Safe,
            ));
        };
        let range = Range {
            client: self.clone(),
            machine: machine.clone(),
            scope: scope.clone(),
            path: path.to_owned(),
            revision: revision.to_owned(),
        };
        let mut cuts = 0;
        let (pass, info) = range.open(offset, length, &mut cuts).await?;
        let (cancelled, _) = watch::channel(false);
        Ok(FileStream {
            range,
            info,
            delivered: AtomicU64::new(0),
            cancelled,
            pump: Mutex::new(Some(pass.pump.clone())),
            reading: tokio::sync::Mutex::new(Reading {
                pass: Some(pass),
                cuts,
                done: false,
            }),
            slot: Mutex::new(Some(slot)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientOptions;
    use crate::conn::ConnectOptions;
    use crate::invite::Invite;
    use serde_json::json;
    use std::collections::HashMap;
    use tokio::io::{AsyncRead, AsyncWriteExt};
    use tokio::sync::mpsc;
    use yahui_protocol::files::FileRoot;
    use yahui_protocol::forward::pump::FrameSink;
    use yahui_protocol::forward::{decode, is_stream_frame, FrameKind, WINDOW};
    use yahui_protocol::network::{LatencyKind, Meter};
    use yahui_protocol::WorkspaceId;

    const MACHINE: &str = "m_1";
    const REVISION: &str = "rev-1";
    const WAIT: Duration = Duration::from_secs(10);

    fn machine() -> MachineId {
        MachineId::from(MACHINE)
    }

    fn scope() -> FileScope {
        FileScope::Workspace {
            workspace_id: WorkspaceId::from("w_1"),
        }
    }

    /// `n` bytes in which no two nearby ranges are alike.
    fn file(n: usize) -> Arc<Vec<u8>> {
        Arc::new(
            (0..n as u64)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                .collect(),
        )
    }

    /// How the played machine serves a `files.stream` it accepts.
    #[derive(Clone, Copy)]
    enum Serve {
        /// The range, then `EOF`.
        Range,
        /// The first `n` bytes of the range, then nothing more.
        Stall(u64),
        /// The first `n` bytes, then `EOF` (fewer than the answer said).
        ShortEof(u64),
        /// The first `n` bytes, then `RESET changed` (the file shrank).
        Shrank(u64),
        /// Every `files.stream` is refused with this code.
        Refuse(&'static str),
        /// The answer comes this long after the request.
        Late(Duration),
    }

    #[derive(Debug, Clone)]
    enum Ev {
        Asked(FilesStreamParams),
        /// The answer of stream `id` was written.
        Answered(u64),
        /// The client reset stream `id` with `reason`.
        Reset(u64, String),
    }

    struct Out(mpsc::UnboundedSender<Vec<u8>>);

    impl FrameSink for Out {
        fn send_frame(&self, frame: Vec<u8>) -> bool {
            self.0.send(frame).is_ok()
        }
    }

    /// One connection of a hub with the machine behind it, played here. It
    /// answers the hello and lists the machine online; a `files.stream` of
    /// `data` at [`REVISION`] is checked and answered as the source does
    /// (the range clamped to the end) and served by a pump of its own as
    /// `serve` says; every other request gets `{}`. Dropping it ends the
    /// connection.
    struct Played {
        events: mpsc::UnboundedReceiver<Ev>,
        seen: Vec<Ev>,
        /// What each stream's pump sent.
        sent: Arc<Mutex<Vec<Arc<PumpStats>>>>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Played {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    fn answer_stream(
        p: &FilesStreamParams,
        size: u64,
        serve: Serve,
    ) -> Result<FilesStreamResult, ApiError> {
        if let Serve::Refuse(code) = serve {
            return Err(ApiError::new(code, "refused here", Retry::Safe));
        }
        if p.revision != REVISION {
            return Err(ApiError::new(
                ApiErrorCode::RevisionConflict,
                "the file changed",
                Retry::AfterResync,
            ));
        }
        assert!(p.offset <= size, "past the end");
        let rest = size - p.offset;
        Ok(FilesStreamResult {
            root: FileRoot {
                scope: p.scope.clone(),
                dir: Some("/Users/example/project".into()),
            },
            path: p.path.clone(),
            stream_id: p.stream_id,
            mime: "video/mp4".into(),
            size,
            revision: REVISION.into(),
            offset: p.offset,
            length: p.length.map_or(rest, |l| l.min(rest)),
        })
    }

    impl Played {
        async fn connect(client: &Client, data: Arc<Vec<u8>>, serve: Serve) -> Played {
            let (near, far) = tokio::io::duplex(1 << 20);
            let (ev_tx, events) = mpsc::unbounded_channel();
            let sent: Arc<Mutex<Vec<Arc<PumpStats>>>> = Arc::default();
            let sent2 = sent.clone();
            let task = tokio::spawn(async move {
                let (mut rd, mut wr) = tokio::io::split(far);
                let (in_tx, mut in_rx) = mpsc::unbounded_channel::<Vec<u8>>();
                let mut reader = tokio::task::JoinSet::new();
                reader.spawn(async move {
                    loop {
                        let mut h = [0u8; 4];
                        if rd.read_exact(&mut h).await.is_err() {
                            return;
                        }
                        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
                        if rd.read_exact(&mut b).await.is_err() || in_tx.send(b).is_err() {
                            return;
                        }
                    }
                });
                let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
                let out: Arc<dyn FrameSink> = Arc::new(Out(out_tx.clone()));
                let mut pumps: HashMap<u64, Pump> = HashMap::new();
                // Read ends that never yield (a stalled file), kept open.
                let mut stalls = Vec::new();
                loop {
                    let frame = tokio::select! {
                        f = in_rx.recv() => match f {
                            Some(f) => f,
                            None => return,
                        },
                        o = out_rx.recv() => {
                            let Some(o) = o else { return };
                            let mut b = (o.len() as u32).to_be_bytes().to_vec();
                            b.extend_from_slice(&o);
                            if wr.write_all(&b).await.is_err() {
                                return;
                            }
                            continue;
                        }
                    };
                    if is_stream_frame(&frame) {
                        let Some(f) = decode(&frame) else { continue };
                        if f.kind == FrameKind::Reset {
                            let _ = ev_tx.send(Ev::Reset(f.stream_id, f.reason().to_owned()));
                        }
                        if let Some(p) = pumps.get(&f.stream_id) {
                            p.on_frame(&f);
                        }
                        continue;
                    }
                    let req: Value = serde_json::from_slice(&frame).unwrap();
                    let reply = |result: Result<Value, ApiError>| {
                        let v = match result {
                            Ok(r) => json!({"jsonrpc": "2.0", "id": req["id"], "result": r}),
                            Err(e) => json!({"jsonrpc": "2.0", "id": req["id"], "error": RpcError::from(e)}),
                        };
                        serde_json::to_vec(&v).unwrap()
                    };
                    let p = match req["method"].as_str().unwrap_or("") {
                        FILES_STREAM => serde_json::from_value::<FilesStreamParams>(req["params"].clone()).unwrap(),
                        "session.hello" => {
                            let _ = out_tx.send(reply(Ok(json!({"gateway_id": "gw"}))));
                            continue;
                        }
                        "machines.watch" => {
                            let list = json!({"machines": [{"id": MACHINE, "label": MACHINE, "transport": "ssh",
                                "enabled": true, "order": 0, "connection": "online", "last_error": null,
                                "protocols": {"catalog": 1, "files": 1}}]});
                            let _ = out_tx.send(reply(Ok(json!({"watch_id": "mw", "cache_epoch": "e", "seq": "0", "snapshot": list}))));
                            continue;
                        }
                        _ => {
                            let _ = out_tx.send(reply(Ok(json!({}))));
                            continue;
                        }
                    };
                    let _ = ev_tx.send(Ev::Asked(p.clone()));
                    let r = match answer_stream(&p, data.len() as u64, serve) {
                        Ok(r) => r,
                        Err(e) => {
                            let _ = out_tx.send(reply(Err(e)));
                            continue;
                        }
                    };
                    let range = data[r.offset as usize..(r.offset + r.length) as usize].to_vec();
                    let first = |n: u64| std::io::Cursor::new(range[..(n as usize).min(range.len())].to_vec());
                    let mut stall = || {
                        let (never, kept) = tokio::io::duplex(1);
                        stalls.push(kept);
                        never
                    };
                    let reader: Box<dyn AsyncRead + Unpin + Send> = match serve {
                        Serve::Range | Serve::Late(_) | Serve::Refuse(_) => Box::new(std::io::Cursor::new(range.clone())),
                        Serve::Stall(n) | Serve::Shrank(n) => Box::new(first(n).chain(stall())),
                        Serve::ShortEof(n) => Box::new(first(n)),
                    };
                    let stats = Arc::new(PumpStats::default());
                    sent2.lock().unwrap().push(stats.clone());
                    let pump = Pump::with_io(
                        p.stream_id,
                        reader,
                        tokio::io::sink(),
                        out.clone(),
                        PumpOptions::default(),
                        stats.clone(),
                        |_| {},
                    );
                    pumps.insert(p.stream_id, pump.clone());
                    if let Serve::Shrank(n) = serve {
                        let pump = pump.clone();
                        tokio::spawn(async move {
                            while stats.sent.load(Ordering::SeqCst) < n {
                                tokio::time::sleep(Duration::from_millis(5)).await;
                            }
                            pump.reset("changed");
                        });
                    }
                    // The answer first, then the bytes.
                    let answer = reply(Ok(serde_json::to_value(&r).unwrap()));
                    let (out_tx, ev_tx) = (out_tx.clone(), ev_tx.clone());
                    let delay = match serve {
                        Serve::Late(d) => d,
                        _ => Duration::ZERO,
                    };
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        let _ = out_tx.send(answer);
                        let _ = ev_tx.send(Ev::Answered(r.stream_id));
                        pump.start();
                    });
                }
            });
            let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
            let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
            let c = Connection::handshake(
                &invite,
                near,
                &ConnectOptions::default(),
                meter,
                "tls",
                "192.0.2.4:7443",
                crate::wire::WireCount::new(),
                None,
            )
            .await
            .unwrap();
            client.serve_played(c);
            Played {
                events,
                seen: Vec::new(),
                sent,
                task,
            }
        }

        /// Bytes every stream's pump sent so far.
        fn sent(&self) -> u64 {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .map(|s| s.sent.load(Ordering::SeqCst))
                .sum()
        }

        /// Every event so far.
        fn events(&mut self) -> &[Ev] {
            while let Ok(e) = self.events.try_recv() {
                self.seen.push(e);
            }
            &self.seen
        }

        /// The `files.stream` params read so far.
        fn asked(&mut self) -> Vec<FilesStreamParams> {
            self.events()
                .iter()
                .filter_map(|e| match e {
                    Ev::Asked(p) => Some(p.clone()),
                    _ => None,
                })
                .collect()
        }

        /// Waits until some event so far gives `Some`.
        async fn wait<T>(&mut self, what: &str, f: impl Fn(&Ev) -> Option<T>) -> T {
            tokio::time::timeout(WAIT, async {
                loop {
                    if let Some(v) = self.events().iter().find_map(&f) {
                        return v;
                    }
                    match self.events.recv().await {
                        Some(e) => self.seen.push(e),
                        None => std::future::pending().await,
                    }
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{what}"))
        }

        /// Waits for the client's `RESET` of stream `id`; its reason.
        async fn reset_of(&mut self, id: u64) -> String {
            self.wait("the stream is reset", |e| match e {
                Ev::Reset(s, r) if *s == id => Some(r.clone()),
                _ => None,
            })
            .await
        }
    }

    /// A client whose machine is reached through a played hub serving `data`.
    async fn played(data: &Arc<Vec<u8>>, serve: Serve) -> (Client, Played) {
        let c = Client::played(ClientOptions::default());
        let hub = Played::connect(&c, data.clone(), serve).await;
        c.wait_for(WAIT, |c| c.route_conn(&machine()).map(|_| ()))
            .await
            .expect("a route");
        (c, hub)
    }

    async fn open(c: &Client, offset: u64, length: Option<u64>) -> Result<FileStream, FilesError> {
        tokio::time::timeout(
            WAIT,
            c.files_stream(&machine(), &scope(), "out/demo.mp4", REVISION, offset, length),
        )
        .await
        .expect("answered")
    }

    async fn next(s: &FileStream) -> Result<Option<Vec<u8>>, FilesError> {
        tokio::time::timeout(WAIT, s.next()).await.expect("next returns")
    }

    /// Every byte up to the end (or the error).
    async fn rest(s: &FileStream) -> Result<Vec<u8>, FilesError> {
        let mut out = Vec::new();
        while let Some(b) = next(s).await? {
            assert!(!b.is_empty() && b.len() <= NEXT_MAX, "a chunk of {}", b.len());
            out.extend_from_slice(&b);
        }
        Ok(out)
    }

    /// Reads until `n` bytes have been handed out in all.
    async fn upto(s: &FileStream, n: u64) -> Vec<u8> {
        let mut out = Vec::new();
        while s.delivered() < n {
            out.extend_from_slice(&next(s).await.unwrap().expect("more bytes"));
        }
        out
    }

    fn code(e: &FilesError) -> String {
        e.code().unwrap_or_default()
    }

    /// Three ranges (a length, to the end, a length past the end) and an
    /// empty one at the end: the bytes are the file's, at most 256 KiB per
    /// `next`, each range opened at the revision given.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_bytes_of_each_range_are_the_files() {
        let data = file(1_500_000);
        let (c, mut hub) = played(&data, Serve::Range).await;
        let size = data.len() as u64;
        for (offset, length, end) in [
            (0, Some(100_000), 100_000),
            (700_000, None, size),
            (1_400_000, Some(500_000), size),
        ] {
            let s = open(&c, offset, length).await.unwrap();
            assert_eq!((s.info().offset, s.info().length), (offset, end - offset));
            assert_eq!(rest(&s).await.unwrap(), data[offset as usize..end as usize]);
            assert_eq!(s.delivered(), end - offset);
        }
        let s = open(&c, size, None).await.unwrap();
        assert_eq!(s.info().length, 0);
        assert_eq!(next(&s).await.unwrap(), None);
        let asked = hub.asked();
        let shapes: Vec<(u64, Option<u64>, &str)> = asked
            .iter()
            .map(|p| (p.offset, p.length, p.revision.as_str()))
            .collect();
        assert_eq!(
            shapes,
            [
                (0, Some(100_000), REVISION),
                (700_000, None, REVISION),
                (1_400_000, Some(500_000), REVISION),
                (size, None, REVISION)
            ]
        );
        c.shutdown();
    }

    /// `cancel` resets the stream at the machine with `closed`, and `next`
    /// then ends; dropping a stream does the same.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancel_resets_the_stream_at_the_machine() {
        let data = file(4 << 20);
        let (c, mut hub) = played(&data, Serve::Range).await;
        let s = open(&c, 0, None).await.unwrap();
        assert!(next(&s).await.unwrap().is_some());
        s.cancel();
        let id = s.info().stream_id;
        assert_eq!(hub.reset_of(id).await, "closed");
        assert_eq!(next(&s).await.unwrap(), None);
        let dropped = open(&c, 0, None).await.unwrap();
        let id = dropped.info().stream_id;
        drop(dropped);
        assert_eq!(hub.reset_of(id).await, "closed");
        c.shutdown();
    }

    /// A consumer that stops asking stops the machine: what it sent stays
    /// within the window and the pipe, and nothing is lost when the
    /// consumer goes on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_consumer_that_stops_asking_stops_the_machine() {
        let data = file(8 << 20);
        let (c, hub) = played(&data, Serve::Range).await;
        let s = open(&c, 0, None).await.unwrap();
        // Until it has stopped sending.
        let mut last = u64::MAX;
        tokio::time::timeout(WAIT, async {
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let now = hub.sent();
                if now == last && now > 0 {
                    return;
                }
                last = now;
            }
        })
        .await
        .expect("the machine stops sending");
        let sent = hub.sent();
        assert!(
            sent >= PIPE_BYTES as u64 && sent <= u64::from(WINDOW) + PIPE_BYTES as u64,
            "sent {sent}"
        );
        assert_eq!(s.delivered(), 0);
        assert_eq!(rest(&s).await.unwrap(), *data);
        c.shutdown();
    }

    /// The hub connection drops mid-stream: the stream goes on over the new
    /// connection from the first byte not handed out, at the same revision,
    /// and the bytes stay the file's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lost_connection_is_resumed_where_the_handed_out_bytes_end() {
        let data = file(2 << 20);
        let (c, first) = played(&data, Serve::Stall(600_000)).await;
        let s = Arc::new(open(&c, 1000, None).await.unwrap());
        let mut got = upto(&s, 600_000).await;
        drop(first);
        c.wait_for(WAIT, |c| c.route_conn(&machine()).is_none().then_some(()))
            .await
            .expect("the route is gone");
        let reading = {
            let s = s.clone();
            tokio::spawn(async move { rest(&s).await })
        };
        let mut second = Played::connect(&c, data.clone(), Serve::Range).await;
        got.extend(reading.await.unwrap().unwrap());
        assert_eq!(got, data[1000..]);
        let asked = second.asked();
        assert_eq!(asked.len(), 1);
        let total = data.len() as u64 - 1000;
        assert_eq!(
            (asked[0].offset, asked[0].length, asked[0].revision.as_str()),
            (601_000, Some(total - 600_000), REVISION)
        );
        c.shutdown();
    }

    /// The machine's route moves to another connection while the first
    /// still stands: the stream there is reset and goes on over the new one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_moved_route_carries_the_stream_on() {
        let data = file(1 << 20);
        let (c, mut first) = played(&data, Serve::Stall(300_000)).await;
        let s = open(&c, 0, None).await.unwrap();
        let mut got = upto(&s, 300_000).await;
        let old = c.route_conn(&machine()).unwrap();
        let mut second = Played::connect(&c, data.clone(), Serve::Range).await;
        c.wait_for(WAIT, |c| {
            c.route_conn(&machine())
                .filter(|n| !Arc::ptr_eq(n, &old))
                .map(|_| ())
        })
        .await
        .expect("the route moved");
        got.extend(rest(&s).await.unwrap());
        assert_eq!(got, *data);
        assert_eq!(first.reset_of(s.info().stream_id).await, "closed");
        let asked = second.asked();
        assert_eq!(
            asked.iter().map(|p| p.offset).collect::<Vec<_>>(),
            [300_000]
        );
        c.shutdown();
    }

    /// A changed file is `revision_conflict`: refused at the open, reset
    /// with `changed` on the way, or ended before its length.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_changed_file_is_a_revision_conflict() {
        let data = file(1 << 20);
        let (c, _hub) = played(&data, Serve::Range).await;
        let e = c
            .files_stream(&machine(), &scope(), "out/demo.mp4", "rev-0", 0, None)
            .await
            .unwrap_err();
        assert_eq!(code(&e), "revision_conflict");
        c.shutdown();
        for serve in [Serve::Shrank(100_000), Serve::ShortEof(100_000)] {
            let (c, _hub) = played(&data, serve).await;
            let s = open(&c, 0, None).await.unwrap();
            let e = rest(&s).await.unwrap_err();
            assert_eq!(code(&e), "revision_conflict", "{e}");
            assert!(s.delivered() <= 100_000);
            assert_eq!(next(&s).await.unwrap(), None, "it has ended");
            c.shutdown();
        }
    }

    /// At most 16 media streams per client; a cancelled, dropped or
    /// finished one gives its place back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_client_holds_at_most_sixteen_media_streams() {
        let data = file(1 << 20);
        let (c, _hub) = played(&data, Serve::Range).await;
        let mut open_now = Vec::new();
        for _ in 0..MEDIA_STREAMS_MAX {
            open_now.push(open(&c, 0, None).await.unwrap());
        }
        let e = open(&c, 0, None).await.unwrap_err();
        assert_eq!(code(&e), "resource_limit");
        open_now.pop().unwrap().cancel();
        let s = open(&c, 0, Some(1000)).await.unwrap();
        assert_eq!(code(&open(&c, 0, None).await.unwrap_err()), "resource_limit");
        assert_eq!(rest(&s).await.unwrap(), data[..1000]);
        let again = open(&c, 0, None).await.unwrap();
        drop(again);
        drop(open_now.pop());
        open(&c, 0, None).await.unwrap();
        c.shutdown();
    }

    /// An open the machine's link cannot carry now is tried again, three
    /// times, then refused as `runtime_offline`; the machine's refusal is
    /// final at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_open_is_tried_again_only_when_it_was_cut() {
        let data = file(1000);
        let (c, mut hub) = played(&data, Serve::Refuse("runtime_offline")).await;
        let e = open(&c, 0, None).await.unwrap_err();
        assert_eq!(code(&e), "runtime_offline");
        assert_eq!(hub.asked().len(), 1 + RESUME_TRIES as usize);
        c.shutdown();
        let (c, mut hub) = played(&data, Serve::Refuse("not_media")).await;
        assert_eq!(code(&open(&c, 0, None).await.unwrap_err()), "not_media");
        assert_eq!(hub.asked().len(), 1);
        // The places of failed opens were given back.
        assert_eq!(c.media_streams().load(Ordering::SeqCst), 0);
        c.shutdown();
    }

    /// A stream given up before its answer came is reset at the machine
    /// once the answer is there, never before it: `closed` by the task that
    /// waits for the answer (the only reset an empty range gets), or
    /// `connection_reset` when its first bytes, which follow the answer,
    /// find nobody reading.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stream_given_up_before_its_answer_is_reset_after_it() {
        let data = file(1 << 20);
        let size = data.len() as u64;
        for (offset, reasons) in [(size, &["closed"][..]), (0, &["closed", "connection_reset"][..])] {
            let (c, mut hub) = played(&data, Serve::Late(Duration::from_millis(300))).await;
            let given_up = tokio::time::timeout(
                Duration::from_millis(50),
                c.files_stream(&machine(), &scope(), "out/demo.mp4", REVISION, offset, None),
            )
            .await;
            assert!(given_up.is_err());
            let id = hub
                .wait("the request is read", |e| match e {
                    Ev::Asked(p) => Some(p.stream_id),
                    _ => None,
                })
                .await;
            let reason = hub.reset_of(id).await;
            assert!(reasons.contains(&reason.as_str()), "{offset}: {reason}");
            let order: Vec<&str> = hub
                .events()
                .iter()
                .filter_map(|e| match e {
                    Ev::Answered(s) if *s == id => Some("answered"),
                    Ev::Reset(s, _) if *s == id => Some("reset"),
                    _ => None,
                })
                .collect();
            assert_eq!(order, ["answered", "reset"]);
            assert_eq!(c.media_streams().load(Ordering::SeqCst), 0);
            c.shutdown();
        }
    }

    /// An answer that arrived but was never read (the open was given up
    /// right after it came) resets the stream when it is dropped; one that
    /// had not arrived does not (its waiting task resets it later).
    #[tokio::test]
    async fn an_answer_dropped_unread_resets_only_what_it_opened() {
        let (frames_tx, mut frames) = mpsc::unbounded_channel();
        let pump = |id| {
            Pump::with_io(
                id,
                tokio::io::empty(),
                tokio::io::sink(),
                Arc::new(Out(frames_tx.clone())),
                PumpOptions::default(),
                Arc::default(),
                |_| {},
            )
        };
        let (tx, rx) = oneshot::channel();
        tx.send(Ok(json!({}))).unwrap();
        drop(Answer {
            rx,
            pump: pump(7),
            taken: false,
        });
        let f = frames.try_recv().expect("a frame");
        let f = decode(&f).unwrap();
        assert_eq!((f.kind, f.stream_id, f.reason()), (FrameKind::Reset, 7, "closed"));
        let (tx, rx) = oneshot::channel();
        drop(Answer {
            rx,
            pump: pump(8),
            taken: false,
        });
        assert!(frames.try_recv().is_err(), "nothing before the answer");
        assert!(tx.send(Ok(json!({}))).is_err(), "the waiting task resets it");
    }

    /// No hub reaches the machine within the route wait: `no_route`.
    #[tokio::test(start_paused = true)]
    async fn no_route_after_the_route_wait() {
        let c = Client::start(Vec::new(), ClientOptions::default());
        let e = c
            .files_stream(&machine(), &scope(), "out/demo.mp4", REVISION, 0, None)
            .await
            .unwrap_err();
        assert_eq!(code(&e), "no_route");
        c.shutdown();
    }
}
