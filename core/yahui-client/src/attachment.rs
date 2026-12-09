//! Attachments for a prompt (docs/01-overview/01.07-attachments.md): a
//! file or pasted bytes made usable on the agent's machine, as an opaque id
//! to send with `prompt.submit`.
//!
//! [`Client::attach`] starts one and returns an [`Attachment`] handle:
//! progress ([`Attachment::progress`] / [`Attachment::changed`]), cancel,
//! and the result ([`Attachment::wait`]). For a file path it first asks
//! the machine to refer to the file where it is (`attachment.reference`):
//! the machine allows that only when this client runs on it (the Mac app
//! and This Mac), nothing is copied. Otherwise, and for bytes (a pasted
//! image), it uploads: `attachment.begin` (resumes a cut upload, reuses an
//! identical one), then one stream of `DATA` frames per
//! `attachment.write` (window [`UPLOAD_WINDOW`], no base64), then
//! `attachment.finish` (size and SHA-256 checked). A connection lost on
//! the way resumes from what the machine has, on the route then selected
//! (at most [`RESUME_TRIES`] times).

use crate::client::Client;
use crate::conn::{CallError, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncSeekExt};
use tokio::sync::{oneshot, watch};
use tracing::debug;
use yahui_protocol::agent::AttachmentId;
use yahui_protocol::attachment::{
    AttachmentBeginResult, AttachmentInfo, AttachmentTarget, ATTACHMENT_ABORT, ATTACHMENT_BEGIN,
    ATTACHMENT_FINISH, ATTACHMENT_REFERENCE, ATTACHMENT_WRITE, MAX_BYTES, UPLOAD_WINDOW,
};
use yahui_protocol::forward::pump::{Pump, PumpEnd, PumpOptions, PumpStats};
use yahui_protocol::MachineId;

/// How often a cut upload is resumed before it fails.
pub const RESUME_TRIES: u32 = 3;
/// How long an upload waits for a route to its machine.
pub const ROUTE_WAIT: Duration = Duration::from_secs(10);
/// How long `attachment.begin` and `attachment.finish` may go unanswered
/// before the pass counts as cut and resumes on the route then selected:
/// a request the hub forwarded on a link to the machine that was replaced
/// meanwhile is never answered (a phone's first upload right after its
/// routes opened stayed in Preparing).
pub const REQUEST_WAIT: Duration = Duration::from_secs(15);
/// How often progress is published while bytes flow.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// What to attach.
#[derive(Debug, Clone)]
pub enum AttachmentSource {
    /// A file of this device (referred to in place when the machine is
    /// this device, else uploaded).
    Path(PathBuf),
    /// Bytes without a file (a pasted image): always uploaded. `name`
    /// gives the type (`image.png`).
    Bytes { name: String, data: Arc<Vec<u8>> },
}

/// Where an attachment is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentState {
    /// Reading the file and its digest, or asking the machine.
    Preparing,
    /// Bytes on their way (`sent` of `size`).
    Uploading,
    /// Ready to send ([`AttachmentInfo`]).
    Ready(AttachmentInfo),
    /// Failed: `code` as in [`AttachError::code`].
    Failed {
        code: String,
        message: String,
    },
    Cancelled,
}

/// Progress of one attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentProgress {
    pub name: String,
    pub size: u64,
    /// Bytes the machine has or that are on their way.
    pub sent: u64,
    pub state: AttachmentState,
}

/// Why an attachment failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AttachError {
    #[error("no hub reaches machine {0}")]
    NoRoute(MachineId),
    /// `code`: the machine's reason (`too_large`, `store_full`,
    /// `digest_mismatch`, `not_supported`, `forbidden`, `binding_changed`,
    /// `not_found`, `permission_denied`, `not_regular_file`, …), or
    /// `read_failed` (this device could not read the file), `cancelled`,
    /// `connection_lost`.
    #[error("{code}: {message}")]
    Refused { code: String, message: String },
}

impl AttachError {
    pub fn code(&self) -> String {
        match self {
            AttachError::NoRoute(_) => "no_route".into(),
            AttachError::Refused { code, .. } => code.clone(),
        }
    }

    fn new(code: &str, message: impl Into<String>) -> AttachError {
        AttachError::Refused {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<CallError> for AttachError {
    fn from(e: CallError) -> Self {
        let message = e.api().map(|a| a.message).unwrap_or_else(|| e.to_string());
        AttachError::Refused {
            code: e.code().unwrap_or_else(|| "connection_lost".into()),
            message,
        }
    }
}

/// One attachment being made (cheap to clone).
#[derive(Clone)]
pub struct Attachment {
    progress: watch::Receiver<AttachmentProgress>,
    cancel: watch::Sender<bool>,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("progress", &*self.progress.borrow())
            .finish()
    }
}

impl Attachment {
    /// The progress now.
    pub fn progress(&self) -> AttachmentProgress {
        self.progress.borrow().clone()
    }

    /// A change this handle has not handed out yet, without waiting (an
    /// upload that finished before anyone asked: its last state).
    /// (`changed` polled once: unlike `has_changed`, it still reports a
    /// last value after the upload's sender is gone.)
    pub async fn unseen(&mut self) -> Option<AttachmentProgress> {
        match tokio::time::timeout(Duration::ZERO, self.progress.changed()).await {
            Ok(Ok(())) => Some(self.progress.borrow_and_update().clone()),
            _ => None,
        }
    }

    /// Waits for the next change of the progress (`None`: no more).
    pub async fn changed(&mut self) -> Option<AttachmentProgress> {
        self.progress.changed().await.ok()?;
        Some(self.progress.borrow_and_update().clone())
    }

    /// Stops it: an upload on its way ends and the machine drops what it
    /// received (`attachment.abort`).
    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }

    /// The result: what the prompt will refer to.
    pub async fn wait(&self) -> Result<AttachmentInfo, AttachError> {
        let mut rx = self.progress.clone();
        loop {
            let p = rx.borrow_and_update().clone();
            match p.state {
                AttachmentState::Ready(i) => return Ok(i),
                AttachmentState::Failed { code, message } => {
                    return Err(AttachError::Refused { code, message })
                }
                AttachmentState::Cancelled => {
                    return Err(AttachError::new("cancelled", "cancelled"))
                }
                _ => {}
            }
            if rx.changed().await.is_err() {
                return Err(AttachError::new("cancelled", "the client is gone"));
            }
        }
    }
}

/// The SHA-256 (lowercase hex) and size of a source.
async fn digest(source: &AttachmentSource) -> Result<(String, u64), AttachError> {
    match source {
        AttachmentSource::Bytes { data, .. } => {
            Ok((hex(&Sha256::digest(data.as_slice())), data.len() as u64))
        }
        AttachmentSource::Path(p) => {
            let p = p.clone();
            tokio::task::spawn_blocking(move || -> std::io::Result<(String, u64)> {
                use std::io::Read;
                let mut f = std::fs::File::open(&p)?;
                let m = f.metadata()?;
                if !m.is_file() {
                    return Err(std::io::Error::other("not a regular file"));
                }
                if m.len() > MAX_BYTES {
                    return Ok((String::new(), m.len()));
                }
                let mut h = Sha256::new();
                let mut buf = vec![0u8; 256 * 1024];
                let mut n_total = 0u64;
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    n_total += n as u64;
                    h.update(&buf[..n]);
                }
                Ok((hex(&h.finalize()), n_total))
            })
            .await
            .map_err(|e| AttachError::new("read_failed", e.to_string()))?
            .map_err(|e| AttachError::new("read_failed", e.to_string()))
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn name_of(source: &AttachmentSource) -> String {
    match source {
        AttachmentSource::Bytes { name, .. } => name.clone(),
        AttachmentSource::Path(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into()),
    }
}

/// The source's bytes from `offset`.
async fn reader_at(
    source: &AttachmentSource,
    offset: u64,
) -> Result<Box<dyn AsyncRead + Unpin + Send>, AttachError> {
    match source {
        AttachmentSource::Bytes { data, .. } => {
            let mut c = std::io::Cursor::new(ArcBytes(data.clone()));
            c.set_position(offset);
            Ok(Box::new(c))
        }
        AttachmentSource::Path(p) => {
            let mut f = tokio::fs::File::open(p)
                .await
                .map_err(|e| AttachError::new("read_failed", e.to_string()))?;
            f.seek(SeekFrom::Start(offset))
                .await
                .map_err(|e| AttachError::new("read_failed", e.to_string()))?;
            Ok(Box::new(f))
        }
    }
}

/// Shared bytes as `AsRef<[u8]>` (a cursor over a pasted image).
struct ArcBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for ArcBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

struct Job {
    client: Client,
    machine: MachineId,
    target: AttachmentTarget,
    source: AttachmentSource,
    progress: watch::Sender<AttachmentProgress>,
    cancel: watch::Receiver<bool>,
}

impl Job {
    fn set(&self, f: impl FnOnce(&mut AttachmentProgress)) {
        self.progress.send_modify(f);
    }

    fn cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// The connection of the machine's route, waiting for one.
    async fn conn(&self) -> Result<Arc<Connection>, AttachError> {
        let deadline = tokio::time::Instant::now() + ROUTE_WAIT;
        loop {
            if let Some(c) = self.client.route_conn(&self.machine) {
                return Ok(c);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(AttachError::NoRoute(self.machine.clone()));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn run(self) {
        let r = self.attach().await;
        let state = match r {
            Ok(i) => AttachmentState::Ready(i),
            Err(_) if self.cancelled() => AttachmentState::Cancelled,
            Err(e) => AttachmentState::Failed {
                code: e.code(),
                message: e.to_string(),
            },
        };
        self.set(|p| {
            if let AttachmentState::Ready(i) = &state {
                p.sent = i.size;
                p.size = i.size;
            }
            p.state = state;
        });
    }

    async fn attach(&self) -> Result<AttachmentInfo, AttachError> {
        // A file of this device: referred to in place when the machine
        // says this client is on it.
        if let AttachmentSource::Path(p) = &self.source {
            let abs = std::path::absolute(p)
                .map_err(|e| AttachError::new("read_failed", e.to_string()))?;
            let conn = self.conn().await?;
            let r = conn
                .request(
                    ATTACHMENT_REFERENCE,
                    json!({"machine_id": self.machine, "target": self.target, "path": abs.to_string_lossy()}),
                )
                .await;
            match r {
                Ok(v) => {
                    return serde_json::from_value(v)
                        .map_err(|e| AttachError::new("protocol", e.to_string()))
                }
                Err(e) if e.code().as_deref() == Some("forbidden") => {}
                Err(e) => return Err(e.into()),
            }
        }
        let (sha, size) = digest(&self.source).await?;
        self.set(|p| p.size = size);
        if size > MAX_BYTES {
            return Err(AttachError::new(
                "too_large",
                format!("an attachment may have at most {MAX_BYTES} bytes"),
            ));
        }
        let name = name_of(&self.source);
        let mut tries = 0;
        loop {
            if self.cancelled() {
                return Err(AttachError::new("cancelled", "cancelled"));
            }
            match self.upload_once(&name, &sha, size).await {
                Ok(i) => return Ok(i),
                Err(Cut::Fatal(e)) => return Err(e),
                Err(Cut::Lost(e)) => {
                    tries += 1;
                    if tries > RESUME_TRIES {
                        return Err(e);
                    }
                    debug!(machine = %self.machine, error = %e, "upload cut; resuming");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    /// One pass: begin (where to go on), one write stream, finish.
    async fn upload_once(&self, name: &str, sha: &str, size: u64) -> Result<AttachmentInfo, Cut> {
        let conn = self.conn().await.map_err(Cut::Lost)?;
        let unanswered = |what: &str| Cut::Lost(AttachError::new("timeout", format!("{what} was not answered")));
        let begin = tokio::time::timeout(
            REQUEST_WAIT,
            conn.request(
                ATTACHMENT_BEGIN,
                json!({"machine_id": self.machine, "target": self.target, "name": name, "size": size, "sha256": sha}),
            ),
        )
        .await
        .map_err(|_| unanswered(ATTACHMENT_BEGIN))?
        .map_err(Cut::of)?;
        let begin: AttachmentBeginResult = serde_json::from_value(begin)
            .map_err(|e| Cut::Fatal(AttachError::new("protocol", e.to_string())))?;
        let id = begin.attachment_id.clone();
        if begin.complete {
            if let Some(i) = begin.attachment {
                return Ok(i);
            }
        }
        if begin.received < size {
            self.set(|p| {
                p.sent = begin.received;
                p.state = AttachmentState::Uploading;
            });
            self.write(&conn, &id, begin.received).await?;
        }
        let v = tokio::time::timeout(
            REQUEST_WAIT,
            conn.request(
                ATTACHMENT_FINISH,
                json!({"machine_id": self.machine, "attachment_id": id}),
            ),
        )
        .await
        .map_err(|_| unanswered(ATTACHMENT_FINISH))?
        .map_err(Cut::of)?;
        serde_json::from_value(v)
            .map_err(|e| Cut::Fatal(AttachError::new("protocol", e.to_string())))
    }

    /// One `attachment.write` stream from `offset` to the end.
    async fn write(
        &self,
        conn: &Arc<Connection>,
        id: &AttachmentId,
        offset: u64,
    ) -> Result<(), Cut> {
        let reader = reader_at(&self.source, offset).await.map_err(Cut::Fatal)?;
        let sid = conn.new_stream_id();
        let stats = Arc::new(PumpStats::default());
        let (end_tx, end_rx) = oneshot::channel();
        let weak = Arc::downgrade(conn);
        let opts = PumpOptions {
            window: UPLOAD_WINDOW,
            ..PumpOptions::default()
        };
        let pump = Pump::with_io(
            sid,
            reader,
            tokio::io::sink(),
            conn.stream_sink(),
            opts,
            stats.clone(),
            move |end| {
                if let Some(c) = weak.upgrade() {
                    c.remove_stream(sid);
                }
                let _ = end_tx.send(end);
            },
        );
        if !conn.add_stream(pump.clone()) {
            return Err(Cut::Lost(AttachError::new(
                "connection_lost",
                "the connection ended",
            )));
        }
        let r = conn
            .request(
                ATTACHMENT_WRITE,
                json!({"machine_id": self.machine, "attachment_id": id, "offset": offset, "stream_id": sid}),
            )
            .await;
        if let Err(e) = r {
            conn.remove_stream(sid);
            pump.peer_gone("closed");
            return Err(Cut::of(e));
        }
        pump.start();
        let mut cancel = self.cancel.clone();
        let mut tick = tokio::time::interval(PROGRESS_EVERY);
        let mut end_rx = end_rx;
        let end = loop {
            tokio::select! {
                e = &mut end_rx => break e.unwrap_or(PumpEnd::Reset { reason: "closed".into(), local: true }),
                _ = tick.tick() => {
                    let sent = offset + stats.sent.load(std::sync::atomic::Ordering::Relaxed);
                    self.set(|p| p.sent = sent);
                }
                r = cancel.wait_for(|c| *c) => {
                    drop(r);
                    pump.reset("closed");
                    break PumpEnd::Reset { reason: "cancelled".into(), local: true };
                }
            }
        };
        if self.cancelled() {
            let _ = conn
                .request(
                    ATTACHMENT_ABORT,
                    json!({"machine_id": self.machine, "attachment_id": id}),
                )
                .await;
            return Err(Cut::Fatal(AttachError::new("cancelled", "cancelled")));
        }
        let sent = offset + stats.sent.load(std::sync::atomic::Ordering::Relaxed);
        self.set(|p| p.sent = sent);
        match end {
            PumpEnd::Closed => Ok(()),
            PumpEnd::Reset { reason, .. } => Err(Cut::Lost(AttachError::new(
                "connection_lost",
                format!("the upload stream ended: {reason}"),
            ))),
        }
    }
}

/// Why one upload pass ended.
enum Cut {
    /// Resume from what the machine has.
    Lost(AttachError),
    Fatal(AttachError),
}

impl Cut {
    fn of(e: CallError) -> Cut {
        let retry = matches!(e, CallError::Closed)
            || matches!(e.code().as_deref(), Some("runtime_offline"));
        let e = AttachError::from(e);
        if retry {
            Cut::Lost(e)
        } else {
            Cut::Fatal(e)
        }
    }
}

impl Client {
    /// Makes `source` an attachment of the conversation `target` on
    /// `machine` (in the background; see [`Attachment`]).
    pub fn attach(
        &self,
        machine: &MachineId,
        target: AttachmentTarget,
        source: AttachmentSource,
    ) -> Attachment {
        let (tx, rx) = watch::channel(AttachmentProgress {
            name: name_of(&source),
            size: match &source {
                AttachmentSource::Bytes { data, .. } => data.len() as u64,
                AttachmentSource::Path(p) => std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
            },
            sent: 0,
            state: AttachmentState::Preparing,
        });
        let (ctx, crx) = watch::channel(false);
        let job = Job {
            client: self.clone(),
            machine: machine.clone(),
            target,
            source,
            progress: tx,
            cancel: crx,
        };
        // The upload is part of the trace the caller works for
        // (`attachment.upload`).
        crate::trace::spawn(job.run());
        Attachment {
            progress: rx,
            cancel: ctx,
        }
    }

    /// Drops an attachment the machine holds for this device (an upload's
    /// bytes go; a referenced file stays). `false`: it was not there.
    pub async fn attachment_abort(
        &self,
        machine: &MachineId,
        id: &AttachmentId,
    ) -> Result<bool, AttachError> {
        let v = self
            .call(
                machine,
                ATTACHMENT_ABORT,
                json!({"machine_id": machine, "attachment_id": id}),
            )
            .await?;
        Ok(v.get("aborted").and_then(Value::as_bool).unwrap_or(false))
    }
}
