//! The machine's attachment store (`attachment.*`,
//! docs/01-overview/01.07-attachments.md).
//!
//! Layout: `~/.yahui/attachments/` (mode 0700), one directory per
//! attachment named by its random id (0700), holding `.meta.json` (who made
//! it, for which target, size, digest, state, times) and, for an upload,
//! the file itself (0600) under a sanitised version of its original name,
//! so the agent sees the real name and extension. A reference keeps only
//! its `.meta.json`: the referenced file stays where it is and is never
//! touched.
//!
//! An attachment is bound to the device that made it and to its target
//! (terminal, conversation, binding token): any other device or target gets
//! `attachment_unknown`, as if it did not exist.
//!
//! Cleanup ([`AttachmentStore::cleanup`], at start and every
//! [`CLEANUP_INTERVAL`]): an unfinished upload with no bytes for
//! [`PENDING_EXPIRY`] and anything unused for [`IDLE_EXPIRY`] goes; a
//! directory of the store without a readable `.meta.json` goes once it is
//! an hour old. Nothing outside the store is ever removed (symlinks are
//! not followed; only directories named like an id directly in the store).

use crate::store::{base32, random_bytes};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWrite;
use tokio::sync::watch;
use tracing::{debug, info, warn};
use yahui_protocol::agent::AttachmentId;
use yahui_protocol::attachment::*;
use yahui_protocol::forward::pump::Pump;
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

/// Milliseconds since the Unix epoch (injected in tests).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    })
}

/// Where and how big.
#[derive(Clone)]
pub struct AttachmentConfig {
    /// The store; `None`: none (attachments are refused). The daemon sets it
    /// from its state directory ([`dir_for_state`]); tests pass a temporary one.
    pub dir: Option<PathBuf>,
    pub max_bytes: u64,
    pub store_max_bytes: u64,
    pub idle_expiry: Duration,
    pub pending_expiry: Duration,
    pub clock: Clock,
}

impl std::fmt::Debug for AttachmentConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachmentConfig")
            .field("dir", &self.dir)
            .field("max_bytes", &self.max_bytes)
            .field("store_max_bytes", &self.store_max_bytes)
            .finish()
    }
}

impl Default for AttachmentConfig {
    fn default() -> Self {
        AttachmentConfig {
            dir: None,
            max_bytes: MAX_BYTES,
            store_max_bytes: STORE_MAX_BYTES,
            idle_expiry: IDLE_EXPIRY,
            pending_expiry: PENDING_EXPIRY,
            clock: system_clock(),
        }
    }
}

/// The device an attachment is bound to: the hub's `caller.device` (its
/// key, stable across connections and hubs), else that connection; a local
/// caller without a hub is `local`.
pub fn device_of(caller: Option<&yahui_protocol::jsonrpc::Caller>) -> String {
    match caller {
        None => "local".into(),
        Some(c) => c
            .device
            .clone()
            .unwrap_or_else(|| format!("client:{}", c.client_id)),
    }
}

/// Whether the caller is on this machine: a connection to this source's
/// own socket (no hub), or a hub's owner socket with the hub's local link
/// to this source (`caller.local`, set by the hub, never by a client).
pub fn is_local(caller: Option<&yahui_protocol::jsonrpc::Caller>) -> bool {
    caller.is_none_or(|c| c.local)
}

/// The store of the source whose state directory is `state_dir`: beside it,
/// in the source's own home (`~/.yahui/state` → `~/.yahui/attachments`; a
/// test home's `…/mac/state` → `…/mac/attachments`). Never from `$HOME`.
pub fn dir_for_state(state_dir: &std::path::Path) -> PathBuf {
    state_dir
        .parent()
        .map(|p| p.join("attachments"))
        .unwrap_or_else(|| state_dir.join("attachments"))
}

const META: &str = ".meta.json";
const ID_PREFIX: &str = "att_";
/// A directory without a readable `.meta.json` is removed after this.
const STRAY_AGE: Duration = Duration::from_secs(3600);
/// Expired ids are remembered (to say `attachment_expired`) this long.
const TOMBSTONE_AGE: Duration = IDLE_EXPIRY;
/// How long a new write waits for the previous stream of the same upload
/// to end after resetting it.
const SUPERSEDE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    id: String,
    kind: AttachmentKind,
    device: String,
    target: AttachmentTarget,
    /// The stored (sanitised) name.
    name: String,
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mime: Option<String>,
    /// The file the prompt names.
    path: String,
    complete: bool,
    created_ms: u64,
    last_used_ms: u64,
    /// A reference: the file's modification time when registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mtime_ms: Option<u64>,
}

struct Entry {
    meta: Meta,
    /// Bytes stored (an upload).
    received: Arc<AtomicU64>,
    /// Last byte received (ms), for the pending expiry.
    active_ms: Arc<AtomicU64>,
    writer: Option<Writer>,
}

struct Writer {
    pump: Pump,
    ended: watch::Receiver<bool>,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<String, Entry>,
    /// Expired or evicted ids and when.
    expired: HashMap<String, u64>,
}

/// The store of one machine.
pub struct AttachmentStore {
    dir: PathBuf,
    cfg: AttachmentConfig,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for AttachmentStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachmentStore")
            .field("dir", &self.dir)
            .finish()
    }
}

fn err(code: ApiErrorCode, msg: impl Into<String>) -> ApiError {
    ApiError::new(code, msg, Retry::Never)
}

fn err_d(code: ApiErrorCode, msg: impl Into<String>, d: serde_json::Value) -> ApiError {
    let mut e = err(code, msg);
    if let serde_json::Value::Object(m) = d {
        e = e.with_details(m);
    }
    e
}

fn unknown() -> ApiError {
    err(
        ApiErrorCode::AttachmentUnknown,
        "no such attachment for this device and conversation",
    )
}

fn invalid(msg: impl Into<String>) -> ApiError {
    err(ApiErrorCode::Unknown("invalid_params".into()), msg)
}

fn io_failed(what: &str, e: std::io::Error) -> ApiError {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            err(ApiErrorCode::PermissionDenied, format!("{what}: {e}"))
        }
        std::io::ErrorKind::NotFound => err(ApiErrorCode::NotFound, format!("{what}: {e}")),
        _ => ApiError::new(
            ApiErrorCode::ResourceLimit,
            format!("{what}: {e}"),
            Retry::Safe,
        ),
    }
}

/// A file name safe to create in an upload's directory that keeps the
/// original's look and extension: the last path component only; control,
/// bidirectional-override and reserved characters (`/ \ : * ? " < > |`)
/// replaced by `_`; outer spaces and trailing dots dropped; a leading dot
/// prefixed with `_` (no hidden files, never `.meta.json`); Windows device
/// names (`CON`, `NUL`, `COM1`, …) prefixed with `_`; at most
/// [`NAME_MAX_BYTES`] bytes, cut in the stem so the extension stays.
/// Empty, `.` and `..` become `file`. Each upload has its own directory,
/// so equal names never collide.
pub fn sanitize_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let bidi = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    let s: String = last
        .chars()
        .filter(|c| !bidi(*c))
        .map(|c| {
            if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut s = s.trim().trim_end_matches(['.', ' ']).to_owned();
    if s.is_empty() {
        s = "file".into();
    }
    if s.starts_with('.') {
        s = format!("_{s}");
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        s = format!("_{s}");
    }
    if s.len() > NAME_MAX_BYTES {
        let ext = s
            .rfind('.')
            .filter(|&i| i > 0 && s.len() - i <= 16 && !s[i..].contains(' '))
            .map(|i| s[i..].to_owned())
            .unwrap_or_default();
        let mut cut = NAME_MAX_BYTES - ext.len();
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s = format!("{}{ext}", s[..cut].trim_end());
    }
    s
}

fn valid_id(s: &str) -> bool {
    s.len() == ID_PREFIX.len() + 26
        && s.starts_with(ID_PREFIX)
        && s[ID_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

fn new_id() -> String {
    format!("{ID_PREFIX}{}", base32(&random_bytes::<16>()))
}

fn mkdir_private(p: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)?;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
}

fn mtime_ms(m: &std::fs::Metadata) -> Option<u64> {
    m.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 of the first `size` bytes of a file.
fn digest_file(p: &Path, size: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?.take(size);
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// Where an upload's bytes go: the file, never past the declared size.
pub struct UploadSink {
    file: tokio::fs::File,
    received: Arc<AtomicU64>,
    active_ms: Arc<AtomicU64>,
    clock: Clock,
    size: u64,
}

impl AsyncWrite for UploadSink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let have = self.received.load(Ordering::SeqCst);
        if have + buf.len() as u64 > self.size {
            return Poll::Ready(Err(std::io::Error::other(
                "too_large: more bytes than the declared size",
            )));
        }
        match Pin::new(&mut self.file).poll_write(cx, buf) {
            Poll::Ready(Ok(n)) => {
                self.received.fetch_add(n as u64, Ordering::SeqCst);
                let now = (self.clock)();
                self.active_ms.store(now, Ordering::SeqCst);
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.file).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.file).poll_shutdown(cx)
    }
}

/// A write stream to open: the sink and the end signal.
pub struct WriteSlot {
    pub sink: UploadSink,
    pub ended: watch::Sender<bool>,
}

impl AttachmentStore {
    /// Opens (creates) the store and loads what it holds, then cleans up.
    pub fn open(cfg: AttachmentConfig) -> Result<Arc<AttachmentStore>, String> {
        let dir = cfg.dir.clone().ok_or("no attachment store configured")?;
        mkdir_private(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let s = Arc::new(AttachmentStore {
            dir,
            cfg,
            inner: Mutex::new(Inner::default()),
        });
        s.load();
        s.cleanup();
        Ok(s)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn max_bytes(&self) -> u64 {
        self.cfg.max_bytes
    }

    fn now(&self) -> u64 {
        (self.cfg.clock)()
    }

    fn load(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !valid_id(&name) || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Some(meta) = std::fs::read(e.path().join(META))
                .ok()
                .and_then(|b| serde_json::from_slice::<Meta>(&b).ok())
            else {
                continue;
            };
            if meta.id != name {
                continue;
            }
            let received = match meta.kind {
                AttachmentKind::Upload if !meta.complete => std::fs::metadata(&meta.path)
                    .map(|m| m.len().min(meta.size))
                    .unwrap_or(0),
                _ => meta.size,
            };
            let active = meta.last_used_ms;
            inner.entries.insert(
                name,
                Entry {
                    meta,
                    received: Arc::new(AtomicU64::new(received)),
                    active_ms: Arc::new(AtomicU64::new(active)),
                    writer: None,
                },
            );
        }
        info!(dir = %self.dir.display(), attachments = inner.entries.len(), "attachment store loaded");
    }

    fn save(&self, meta: &Meta) {
        let p = self.dir.join(&meta.id).join(META);
        let tmp = self.dir.join(&meta.id).join(".meta.json.tmp");
        let r = (|| -> std::io::Result<()> {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true).mode(0o600);
            std::io::Write::write_all(
                &mut o.open(&tmp)?,
                &serde_json::to_vec(meta).unwrap_or_default(),
            )?;
            std::fs::rename(&tmp, &p)
        })();
        if let Err(e) = r {
            warn!(attachment = %meta.id, error = %e, "could not write the attachment's metadata");
        }
    }

    /// Removes an attachment's directory (only a real directory named like
    /// an id directly in the store; a reference's file is not in it).
    fn remove_dir(&self, id: &str) {
        if !valid_id(id) {
            return;
        }
        let p = self.dir.join(id);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {
                if let Err(e) = std::fs::remove_dir_all(&p) {
                    warn!(attachment = id, error = %e, "could not remove an attachment");
                }
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&p);
            }
            Err(_) => {}
        }
    }

    fn drop_entry(&self, inner: &mut Inner, id: &str, expired: bool) {
        if let Some(e) = inner.entries.remove(id) {
            if let Some(w) = e.writer {
                w.pump.reset("closed");
            }
        }
        if expired {
            inner.expired.insert(id.to_owned(), self.now());
        }
        self.remove_dir(id);
    }

    /// The entry of `id` when it is this device's and target's.
    fn check<'a>(
        inner: &'a mut Inner,
        id: &str,
        device: &str,
        target: Option<&AttachmentTarget>,
    ) -> Result<&'a mut Entry, ApiError> {
        if let Some(e) = inner.entries.get_mut(id) {
            if e.meta.device == device && target.is_none_or(|t| *t == e.meta.target) {
                return Ok(e);
            }
            return Err(unknown());
        }
        if inner.expired.contains_key(id) {
            return Err(err_d(
                ApiErrorCode::AttachmentExpired,
                "the attachment expired; attach it again",
                json!({"reason": "expired"}),
            ));
        }
        Err(unknown())
    }

    fn info(m: &Meta) -> AttachmentInfo {
        AttachmentInfo {
            attachment_id: AttachmentId::from(m.id.clone()),
            kind: m.kind,
            name: m.name.clone(),
            size: m.size,
            mime: m.mime.clone(),
            path: m.path.clone(),
        }
    }

    /// Bytes the uploads take (declared sizes: an unfinished upload holds
    /// its place).
    fn used(inner: &Inner) -> u64 {
        inner
            .entries
            .values()
            .filter(|e| e.meta.kind == AttachmentKind::Upload)
            .map(|e| e.meta.size)
            .sum()
    }

    /// `attachment.begin`.
    pub fn begin(
        &self,
        device: &str,
        target: &AttachmentTarget,
        name: &str,
        size: u64,
        sha256: &str,
        mime: Option<&str>,
    ) -> Result<AttachmentBeginResult, ApiError> {
        if size > self.cfg.max_bytes {
            return Err(err_d(
                ApiErrorCode::TooLarge,
                format!(
                    "an attachment may have at most {} bytes",
                    self.cfg.max_bytes
                ),
                json!({"size": size, "limit": self.cfg.max_bytes}),
            ));
        }
        if size == 0 {
            return Err(invalid("an empty file cannot be attached"));
        }
        if !valid_sha256(sha256) {
            return Err(invalid("sha256 must be 64 lowercase hex digits"));
        }
        let stored = sanitize_name(name);
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        // The same content again: a finished one is reused, an unfinished
        // one resumed.
        let same = inner.entries.values_mut().find(|e| {
            e.meta.kind == AttachmentKind::Upload
                && e.meta.device == device
                && e.meta.target == *target
                && e.meta.name == stored
                && e.meta.size == size
                && e.meta.sha256.as_deref() == Some(sha256)
        });
        if let Some(e) = same {
            e.meta.last_used_ms = now;
            e.active_ms.store(now, Ordering::SeqCst);
            let meta = e.meta.clone();
            let received = e.received.load(Ordering::SeqCst);
            drop(inner);
            self.save(&meta);
            debug!(attachment = %meta.id, received, complete = meta.complete, "attachment begun again");
            return Ok(AttachmentBeginResult {
                attachment_id: AttachmentId::from(meta.id.clone()),
                received: if meta.complete { size } else { received },
                complete: meta.complete,
                attachment: meta.complete.then(|| Self::info(&meta)),
            });
        }
        // Room in the store: the uploads unused for the longest time go.
        let max = self.cfg.store_max_bytes;
        if Self::used(&inner) + size > max {
            let mut done: Vec<(u64, String, u64)> = inner
                .entries
                .values()
                .filter(|e| e.meta.kind == AttachmentKind::Upload && e.meta.complete)
                .map(|e| (e.meta.last_used_ms, e.meta.id.clone(), e.meta.size))
                .collect();
            done.sort();
            let mut used = Self::used(&inner);
            let mut evict = Vec::new();
            for (_, id, sz) in done {
                if used + size <= max {
                    break;
                }
                used -= sz;
                evict.push(id);
            }
            if used + size > max {
                return Err(err_d(
                    ApiErrorCode::StoreFull,
                    "the machine's attachment store is full",
                    json!({"limit": max, "used": used}),
                ));
            }
            for id in evict {
                info!(attachment = %id, "attachment evicted: the store is full");
                self.drop_entry(&mut inner, &id, true);
            }
        }
        let id = new_id();
        let dir = self.dir.join(&id);
        mkdir_private(&dir).map_err(|e| io_failed("the attachment store", e))?;
        let path = dir.join(&stored);
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path);
        if let Err(e) = created {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(io_failed("the attachment store", e));
        }
        let meta = Meta {
            id: id.clone(),
            kind: AttachmentKind::Upload,
            device: device.to_owned(),
            target: target.clone(),
            name: stored,
            size,
            sha256: Some(sha256.to_owned()),
            mime: mime
                .map(str::to_owned)
                .or_else(|| mime_from_name(name).map(str::to_owned)),
            path: path.to_string_lossy().into_owned(),
            complete: false,
            created_ms: now,
            last_used_ms: now,
            mtime_ms: None,
        };
        self.save(&meta);
        inner.entries.insert(
            id.clone(),
            Entry {
                meta,
                received: Arc::new(AtomicU64::new(0)),
                active_ms: Arc::new(AtomicU64::new(now)),
                writer: None,
            },
        );
        debug!(attachment = %id, size, "upload begun");
        Ok(AttachmentBeginResult {
            attachment_id: AttachmentId::from(id),
            received: 0,
            complete: false,
            attachment: None,
        })
    }

    /// `attachment.write`: checks the offset and opens the file there. A
    /// stream still writing to this upload is reset first.
    pub async fn open_write(
        &self,
        device: &str,
        id: &str,
        offset: u64,
    ) -> Result<WriteSlot, ApiError> {
        // A previous stream of this upload (a client that came back on
        // another route) is reset and awaited.
        let prev = {
            let mut inner = self.inner.lock().unwrap();
            let e = Self::check(&mut inner, id, device, None)?;
            e.writer.take()
        };
        if let Some(w) = prev {
            w.pump.reset("closed");
            let mut rx = w.ended;
            let _ = tokio::time::timeout(SUPERSEDE_WAIT, rx.wait_for(|d| *d)).await;
        }
        let (path, size, received, active) = {
            let mut inner = self.inner.lock().unwrap();
            let e = Self::check(&mut inner, id, device, None)?;
            if e.meta.complete || e.meta.kind != AttachmentKind::Upload {
                return Err(invalid(
                    "the attachment is finished; nothing more can be written",
                ));
            }
            if e.writer.is_some() {
                return Err(invalid("another write stream of this upload is open"));
            }
            let have = e.received.load(Ordering::SeqCst);
            if offset != have {
                return Err(err_d(
                    ApiErrorCode::Unknown("invalid_params".into()),
                    format!("write at {have}, not {offset}"),
                    json!({"received": have}),
                ));
            }
            (
                PathBuf::from(&e.meta.path),
                e.meta.size,
                e.received.clone(),
                e.active_ms.clone(),
            )
        };
        let file = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
            let mut f = std::fs::OpenOptions::new().write(true).open(&path)?;
            f.set_len(offset)?;
            f.seek(SeekFrom::Start(offset))?;
            Ok(f)
        })
        .await
        .map_err(|e| invalid(e.to_string()))?
        .map_err(|e| io_failed("the upload", e))?;
        let (ended, _) = watch::channel(false);
        Ok(WriteSlot {
            sink: UploadSink {
                file: tokio::fs::File::from_std(file),
                received,
                active_ms: active,
                clock: self.cfg.clock.clone(),
                size,
            },
            ended,
        })
    }

    /// The stream of [`AttachmentStore::open_write`] runs as `pump`.
    pub fn writer_started(&self, id: &str, pump: Pump, ended: watch::Receiver<bool>) {
        let mut inner = self.inner.lock().unwrap();
        match inner.entries.get_mut(id) {
            Some(e) => e.writer = Some(Writer { pump, ended }),
            None => pump.reset("closed"),
        }
    }

    /// A write stream ended (closed or reset).
    pub fn writer_ended(&self, id: &str, pump_id: u64) {
        let meta = {
            let mut inner = self.inner.lock().unwrap();
            let Some(e) = inner.entries.get_mut(id) else {
                return;
            };
            if e.writer.as_ref().is_some_and(|w| w.pump.id() == pump_id) {
                e.writer = None;
            }
            e.meta.last_used_ms = e.active_ms.load(Ordering::SeqCst).max(e.meta.last_used_ms);
            e.meta.clone()
        };
        self.save(&meta);
    }

    /// `attachment.finish`: waits for an open write stream (at most
    /// [`FINISH_WAIT`]), then checks the size and the digest. A wrong digest
    /// drops the upload.
    pub async fn finish(&self, device: &str, id: &str) -> Result<AttachmentInfo, ApiError> {
        let waiting = {
            let mut inner = self.inner.lock().unwrap();
            let e = Self::check(&mut inner, id, device, None)?;
            if e.meta.complete {
                return Ok(Self::info(&e.meta));
            }
            e.writer.as_ref().map(|w| w.ended.clone())
        };
        if let Some(mut rx) = waiting {
            let _ = tokio::time::timeout(FINISH_WAIT, rx.wait_for(|d| *d)).await;
        }
        let (path, size, sha, received) = {
            let mut inner = self.inner.lock().unwrap();
            let e = Self::check(&mut inner, id, device, None)?;
            if e.meta.complete {
                return Ok(Self::info(&e.meta));
            }
            (
                PathBuf::from(&e.meta.path),
                e.meta.size,
                e.meta.sha256.clone().unwrap_or_default(),
                e.received.load(Ordering::SeqCst),
            )
        };
        if received != size {
            return Err(err_d(
                ApiErrorCode::AttachmentIncomplete,
                format!("{received} of {size} bytes received"),
                json!({"received": received, "size": size}),
            ));
        }
        let got = tokio::task::spawn_blocking(move || digest_file(&path, size))
            .await
            .map_err(|e| invalid(e.to_string()))?
            .map_err(|e| io_failed("the upload", e))?;
        let mut inner = self.inner.lock().unwrap();
        if got != sha {
            info!(attachment = id, "upload dropped: wrong digest");
            self.drop_entry(&mut inner, id, false);
            return Err(err_d(
                ApiErrorCode::DigestMismatch,
                "the received bytes do not have the declared SHA-256",
                json!({"sha256": got}),
            ));
        }
        let now = self.now();
        let e = Self::check(&mut inner, id, device, None)?;
        e.meta.complete = true;
        e.meta.last_used_ms = now;
        let meta = e.meta.clone();
        drop(inner);
        self.save(&meta);
        info!(attachment = id, size, "upload finished");
        Ok(Self::info(&meta))
    }

    /// `attachment.abort`: the attachment and its stored bytes go (a
    /// referenced file stays).
    pub fn abort(&self, device: &str, id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        match inner.entries.get(id) {
            Some(e) if e.meta.device == device => {
                self.drop_entry(&mut inner, id, false);
                true
            }
            _ => false,
        }
    }

    /// `attachment.reference`: a file on this machine, registered where it
    /// is (the caller is known to be on this machine).
    pub fn reference(
        &self,
        device: &str,
        target: &AttachmentTarget,
        path: &str,
    ) -> Result<AttachmentInfo, ApiError> {
        if path.chars().any(char::is_control) {
            return Err(invalid("the path has control characters"));
        }
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(invalid("the path must be absolute"));
        }
        let canon = std::fs::canonicalize(p).map_err(|e| io_failed(path, e))?;
        let m = std::fs::metadata(&canon).map_err(|e| io_failed(path, e))?;
        if !m.is_file() {
            return Err(err(
                ApiErrorCode::NotRegularFile,
                "only a regular file can be attached",
            ));
        }
        if m.len() > self.cfg.max_bytes {
            return Err(err_d(
                ApiErrorCode::TooLarge,
                format!(
                    "an attachment may have at most {} bytes",
                    self.cfg.max_bytes
                ),
                json!({"size": m.len(), "limit": self.cfg.max_bytes}),
            ));
        }
        std::fs::File::open(&canon).map_err(|e| io_failed(path, e))?;
        let canon_s = canon
            .to_str()
            .ok_or_else(|| invalid("the path is not UTF-8"))?
            .to_owned();
        if canon_s.chars().any(char::is_control) {
            return Err(invalid("the path has control characters"));
        }
        let name = canon
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let now = self.now();
        let mut inner = self.inner.lock().unwrap();
        let same = inner.entries.values_mut().find(|e| {
            e.meta.kind == AttachmentKind::Reference
                && e.meta.device == device
                && e.meta.target == *target
                && e.meta.path == canon_s
        });
        let meta = match same {
            Some(e) => {
                e.meta.last_used_ms = now;
                e.meta.size = m.len();
                e.meta.mtime_ms = mtime_ms(&m);
                e.meta.clone()
            }
            None => {
                let id = new_id();
                mkdir_private(&self.dir.join(&id))
                    .map_err(|e| io_failed("the attachment store", e))?;
                let meta = Meta {
                    id: id.clone(),
                    kind: AttachmentKind::Reference,
                    device: device.to_owned(),
                    target: target.clone(),
                    mime: mime_from_name(&name).map(str::to_owned),
                    name,
                    size: m.len(),
                    sha256: None,
                    path: canon_s,
                    complete: true,
                    created_ms: now,
                    last_used_ms: now,
                    mtime_ms: mtime_ms(&m),
                };
                inner.entries.insert(
                    id,
                    Entry {
                        meta: meta.clone(),
                        received: Arc::new(AtomicU64::new(m.len())),
                        active_ms: Arc::new(AtomicU64::new(now)),
                        writer: None,
                    },
                );
                meta
            }
        };
        drop(inner);
        self.save(&meta);
        debug!(attachment = %meta.id, "file referenced");
        Ok(Self::info(&meta))
    }

    /// The attachments of a prompt, in order: each must be this device's,
    /// for this target, finished, and (a reference) still a readable
    /// regular file within the size limit. Marks them used.
    pub fn resolve(
        &self,
        device: &str,
        target: &AttachmentTarget,
        ids: &[AttachmentId],
    ) -> Result<Vec<AttachmentInfo>, ApiError> {
        let now = self.now();
        let mut out = Vec::new();
        let mut touched = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            for id in ids {
                let e = Self::check(&mut inner, id.as_str(), device, Some(target))?;
                if !e.meta.complete {
                    let received = e.received.load(Ordering::SeqCst);
                    return Err(err_d(
                        ApiErrorCode::AttachmentIncomplete,
                        "the upload is not finished",
                        json!({"attachment_id": id, "received": received, "size": e.meta.size}),
                    ));
                }
                if e.meta.kind == AttachmentKind::Reference {
                    match std::fs::metadata(&e.meta.path) {
                        Ok(m) if m.is_file() && m.len() <= self.cfg.max_bytes => {
                            e.meta.size = m.len()
                        }
                        Ok(m) if m.is_file() => {
                            return Err(err_d(
                                ApiErrorCode::TooLarge,
                                "the referenced file grew past the limit",
                                json!({"attachment_id": id, "size": m.len(), "limit": self.cfg.max_bytes}),
                            ))
                        }
                        _ => {
                            return Err(err_d(
                                ApiErrorCode::AttachmentExpired,
                                "the referenced file is gone",
                                json!({"attachment_id": id, "reason": "file_gone"}),
                            ))
                        }
                    }
                } else if !Path::new(&e.meta.path).is_file() {
                    return Err(err_d(
                        ApiErrorCode::AttachmentExpired,
                        "the stored file is gone",
                        json!({"attachment_id": id, "reason": "file_gone"}),
                    ));
                }
                e.meta.last_used_ms = now;
                touched.push(e.meta.clone());
                out.push(Self::info(&e.meta));
            }
        }
        for m in &touched {
            self.save(m);
        }
        Ok(out)
    }

    /// The attachment `id` (any device: for the user message's chips).
    pub fn get(&self, id: &str) -> Option<AttachmentInfo> {
        self.inner
            .lock()
            .unwrap()
            .entries
            .get(id)
            .map(|e| Self::info(&e.meta))
    }

    /// Removes what expired and stray directories. Returns the ids removed.
    pub fn cleanup(&self) -> Vec<String> {
        let now = self.now();
        let idle = self.cfg.idle_expiry.as_millis() as u64;
        let pending = self.cfg.pending_expiry.as_millis() as u64;
        let mut gone = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            let expired: Vec<String> = inner
                .entries
                .values()
                .filter(|e| {
                    if e.writer.is_some() {
                        return false;
                    }
                    if e.meta.complete {
                        now.saturating_sub(e.meta.last_used_ms) >= idle
                    } else {
                        now.saturating_sub(
                            e.active_ms.load(Ordering::SeqCst).max(e.meta.last_used_ms),
                        ) >= pending
                    }
                })
                .map(|e| e.meta.id.clone())
                .collect();
            for id in expired {
                info!(attachment = %id, "attachment expired");
                self.drop_entry(&mut inner, &id, true);
                gone.push(id);
            }
            let keep = TOMBSTONE_AGE.as_millis() as u64;
            inner.expired.retain(|_, at| now.saturating_sub(*at) < keep);
        }
        // Directories nothing knows (a crash between creating and saving).
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !valid_id(&name) || self.inner.lock().unwrap().entries.contains_key(&name) {
                    continue;
                }
                let old = std::fs::symlink_metadata(e.path())
                    .ok()
                    .filter(|m| m.is_dir())
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= STRAY_AGE);
                if old {
                    self.remove_dir(&name);
                    gone.push(name);
                }
            }
        }
        gone
    }

    /// Bytes the uploads take now (tests, diagnostics).
    pub fn used_bytes(&self) -> u64 {
        Self::used(&self.inner.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use tokio::io::AsyncWriteExt;
    use yahui_protocol::agent::BindingToken;

    /// The store follows the source's home (beside its state directory), never `$HOME`;
    /// without a configured directory there is no store (nothing is created anywhere).
    #[test]
    fn the_store_lives_beside_the_state_directory() {
        assert_eq!(
            dir_for_state(Path::new("/u/.yahui/state")),
            PathBuf::from("/u/.yahui/attachments")
        );
        assert_eq!(
            dir_for_state(Path::new("/t/home/mac/state")),
            PathBuf::from("/t/home/mac/attachments")
        );
        let cfg = AttachmentConfig {
            dir: None,
            ..AttachmentConfig::default()
        };
        assert!(AttachmentStore::open(cfg).is_err());
    }

    fn target(n: &str) -> AttachmentTarget {
        AttachmentTarget {
            terminal_id: "t_1".into(),
            conversation_id: format!("cv_{n}").into(),
            binding_token: BindingToken::from("bt_1"),
        }
    }

    fn sha(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    struct T {
        _tmp: tempfile::TempDir,
        store: Arc<AttachmentStore>,
        now: Arc<AtomicU64>,
    }

    fn store(cap: u64) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let now = Arc::new(AtomicU64::new(1_000_000));
        let n = now.clone();
        let cfg = AttachmentConfig {
            dir: Some(tmp.path().join("att")),
            store_max_bytes: cap,
            clock: Arc::new(move || n.load(Ordering::SeqCst)),
            ..AttachmentConfig::default()
        };
        T {
            store: AttachmentStore::open(cfg).unwrap(),
            _tmp: tmp,
            now,
        }
    }

    async fn upload(
        s: &AttachmentStore,
        dev: &str,
        t: &AttachmentTarget,
        name: &str,
        data: &[u8],
    ) -> Result<AttachmentInfo, ApiError> {
        let b = s.begin(dev, t, name, data.len() as u64, &sha(data), None)?;
        if b.complete {
            return Ok(b.attachment.unwrap());
        }
        let id = b.attachment_id.to_string();
        let mut slot = s.open_write(dev, &id, b.received).await?;
        slot.sink
            .write_all(&data[b.received as usize..])
            .await
            .unwrap();
        slot.sink.shutdown().await.unwrap();
        s.finish(dev, &id).await
    }

    #[test]
    fn names_are_sanitised() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\me\\shot.png"), "shot.png");
        assert_eq!(sanitize_name("a\nb\u{7}c?.txt"), "a_b_c_.txt");
        assert_eq!(sanitize_name("evil\u{202e}gnp.exe"), "evilgnp.exe");
        assert_eq!(
            sanitize_name("Bildschirmfoto 2026-12-01 um 10.00.00.png"),
            "Bildschirmfoto 2026-12-01 um 10.00.00.png"
        );
        assert_eq!(sanitize_name("截图 ✓.PNG"), "截图 ✓.PNG");
        assert_eq!(sanitize_name(".meta.json"), "_.meta.json");
        assert_eq!(sanitize_name(".."), "file");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("  . "), "file");
        assert_eq!(sanitize_name("name. . "), "name");
        assert_eq!(sanitize_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_name("COM1"), "_COM1");
        assert_eq!(sanitize_name("comet.txt"), "comet.txt");
        let long = format!("{}.tar.gz", "长".repeat(100));
        let s = sanitize_name(&long);
        assert!(
            s.len() <= NAME_MAX_BYTES && s.ends_with(".gz") && s.starts_with('长'),
            "{s}"
        );
    }

    #[tokio::test]
    async fn upload_resume_dedupe_and_limits() {
        let t = store(STORE_MAX_BYTES);
        let s = &t.store;
        let tg = target("a");
        // Small, and duplicates of the same name each get their own file.
        let a = upload(s, "d1", &tg, "note.txt", b"hello").await.unwrap();
        assert_eq!(
            (a.name.as_str(), a.size, a.kind),
            ("note.txt", 5, AttachmentKind::Upload)
        );
        assert_eq!(std::fs::read(&a.path).unwrap(), b"hello");
        let meta = std::fs::metadata(&a.path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let dir = std::fs::metadata(Path::new(&a.path).parent().unwrap()).unwrap();
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
        let b = upload(s, "d1", &tg, "note.txt", b"other").await.unwrap();
        assert_ne!(a.path, b.path);
        assert!(b.path.ends_with("/note.txt"));
        // The same content again for the same target: reused, no bytes.
        let again = s
            .begin("d1", &tg, "note.txt", 5, &sha(b"hello"), None)
            .unwrap();
        assert!(again.complete);
        assert_eq!(again.attachment_id, a.attachment_id);
        // Another target or device: a new upload.
        assert!(
            !s.begin("d1", &target("b"), "note.txt", 5, &sha(b"hello"), None)
                .unwrap()
                .complete
        );
        assert!(
            !s.begin("d2", &tg, "note.txt", 5, &sha(b"hello"), None)
                .unwrap()
                .complete
        );

        // At the cap; over it.
        let big = vec![7u8; MAX_BYTES as usize];
        let at = upload(s, "d1", &tg, "big.bin", &big).await.unwrap();
        assert_eq!(at.size, MAX_BYTES);
        let e = s
            .begin("d1", &tg, "huge.bin", MAX_BYTES + 1, &sha(b"x"), None)
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TooLarge);

        // Wrong digest: dropped.
        let bad = s.begin("d1", &tg, "x.txt", 3, &sha(b"abc"), None).unwrap();
        let id = bad.attachment_id.to_string();
        let mut w = s.open_write("d1", &id, 0).await.unwrap();
        w.sink.write_all(b"abd").await.unwrap();
        w.sink.shutdown().await.unwrap();
        assert_eq!(
            s.finish("d1", &id).await.unwrap_err().code,
            ApiErrorCode::DigestMismatch
        );
        assert_eq!(
            s.finish("d1", &id).await.unwrap_err().code,
            ApiErrorCode::AttachmentUnknown
        );
        assert!(!s.dir().join(&id).exists());

        // Past the declared size: refused by the sink.
        let r = s.begin("d1", &tg, "y.txt", 2, &sha(b"ab"), None).unwrap();
        let mut w = s
            .open_write("d1", r.attachment_id.as_str(), 0)
            .await
            .unwrap();
        assert!(w.sink.write_all(b"abc").await.is_err());

        // Resume: half, then begin again tells where to go on.
        let data: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
        let r = s
            .begin("d1", &tg, "r.bin", data.len() as u64, &sha(&data), None)
            .unwrap();
        let id = r.attachment_id.to_string();
        let mut w = s.open_write("d1", &id, 0).await.unwrap();
        w.sink.write_all(&data[..100_000]).await.unwrap();
        w.sink.flush().await.unwrap();
        drop(w);
        assert_eq!(
            s.finish("d1", &id).await.unwrap_err().code,
            ApiErrorCode::AttachmentIncomplete
        );
        let again = s
            .begin("d1", &tg, "r.bin", data.len() as u64, &sha(&data), None)
            .unwrap();
        assert_eq!(
            (again.attachment_id.as_str(), again.received, again.complete),
            (id.as_str(), 100_000, false)
        );
        assert!(s.open_write("d1", &id, 5).await.is_err());
        // Another device cannot touch it.
        assert_eq!(
            s.open_write("d2", &id, 100_000).await.err().unwrap().code,
            ApiErrorCode::AttachmentUnknown
        );
        let mut w = s.open_write("d1", &id, 100_000).await.unwrap();
        w.sink.write_all(&data[100_000..]).await.unwrap();
        w.sink.shutdown().await.unwrap();
        let done = s.finish("d1", &id).await.unwrap();
        assert_eq!(std::fs::read(&done.path).unwrap(), data);

        // Sending: the device and target must match; abort removes it.
        let ids = vec![done.attachment_id.clone(), a.attachment_id.clone()];
        assert_eq!(s.resolve("d1", &tg, &ids).unwrap().len(), 2);
        assert_eq!(
            s.resolve("d2", &tg, &ids).unwrap_err().code,
            ApiErrorCode::AttachmentUnknown
        );
        assert_eq!(
            s.resolve("d1", &target("b"), &ids).unwrap_err().code,
            ApiErrorCode::AttachmentUnknown
        );
        let pending = s.begin("d1", &tg, "p.txt", 3, &sha(b"abc"), None).unwrap();
        assert_eq!(
            s.resolve("d1", &tg, &[pending.attachment_id.clone()])
                .unwrap_err()
                .code,
            ApiErrorCode::AttachmentIncomplete
        );
        assert!(!s.abort("d2", a.attachment_id.as_str()));
        assert!(s.abort("d1", a.attachment_id.as_str()));
        assert!(!Path::new(&a.path).exists());
        assert_eq!(
            s.resolve("d1", &tg, &[a.attachment_id.clone()])
                .unwrap_err()
                .code,
            ApiErrorCode::AttachmentUnknown
        );
    }

    #[tokio::test]
    async fn expiry_eviction_and_store_cap() {
        let t = store(25);
        let s = &t.store;
        let tg = target("a");
        let a = upload(s, "d", &tg, "a.txt", &[1u8; 10]).await.unwrap();
        t.now.fetch_add(1000, Ordering::SeqCst);
        let b = upload(s, "d", &tg, "b.txt", &[2u8; 10]).await.unwrap();
        t.now.fetch_add(1000, Ordering::SeqCst);
        // Using `a` makes `b` the oldest unused one: it is evicted for `c`.
        s.resolve("d", &tg, &[a.attachment_id.clone()]).unwrap();
        let c = upload(s, "d", &tg, "c.txt", &[3u8; 10]).await.unwrap();
        assert!(
            Path::new(&a.path).exists()
                && !Path::new(&b.path).exists()
                && Path::new(&c.path).exists()
        );
        assert_eq!(
            s.resolve("d", &tg, &[b.attachment_id.clone()])
                .unwrap_err()
                .code,
            ApiErrorCode::AttachmentExpired
        );
        assert_eq!(s.used_bytes(), 20);
        // An unfinished upload holds its place and is not evicted: full.
        let p = s.begin("d", &tg, "p.txt", 5, &sha(b"12345"), None).unwrap();
        let e = s
            .begin("d", &tg, "q.txt", 25, &sha(b"x"), None)
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::StoreFull);

        // Pending uploads expire after an hour without bytes.
        t.now
            .fetch_add(PENDING_EXPIRY.as_millis() as u64 + 1, Ordering::SeqCst);
        let gone = s.cleanup();
        assert_eq!(gone, vec![p.attachment_id.to_string()]);
        // Finished ones after seven days unused; a reference keeps its file.
        let outside = t._tmp.path().join("mine.png");
        std::fs::write(&outside, b"png").unwrap();
        let r = s.reference("d", &tg, outside.to_str().unwrap()).unwrap();
        assert_eq!(r.kind, AttachmentKind::Reference);
        t.now
            .fetch_add(IDLE_EXPIRY.as_millis() as u64 + 1, Ordering::SeqCst);
        let gone = s.cleanup();
        assert_eq!(gone.len(), 3, "{gone:?}");
        assert!(outside.exists());
        assert_eq!(std::fs::read_dir(s.dir()).unwrap().count(), 0);
        assert_eq!(
            s.resolve("d", &tg, &[r.attachment_id.clone()])
                .unwrap_err()
                .code,
            ApiErrorCode::AttachmentExpired
        );

        // A stray directory (no metadata) is left alone while young; a
        // file that is not an id directory is never touched.
        std::fs::create_dir(s.dir().join(new_id())).unwrap();
        std::fs::write(s.dir().join("README"), b"x").unwrap();
        assert!(s.cleanup().is_empty());
        assert_eq!(std::fs::read_dir(s.dir()).unwrap().count(), 2);
    }

    #[tokio::test]
    async fn references_and_restart() {
        let t = store(STORE_MAX_BYTES);
        let s = &t.store;
        let tg = target("a");
        let dir = t._tmp.path().join("work dir");
        std::fs::create_dir(&dir).unwrap();
        let f = dir.join("plan \"v2\".md");
        std::fs::write(&f, b"# plan").unwrap();
        let link = t._tmp.path().join("link.md");
        std::os::unix::fs::symlink(&f, &link).unwrap();
        let r = s.reference("d", &tg, link.to_str().unwrap()).unwrap();
        assert_eq!(r.path, std::fs::canonicalize(&f).unwrap().to_str().unwrap());
        assert_eq!(
            (r.name.as_str(), r.mime.as_deref()),
            ("plan \"v2\".md", Some("text/markdown"))
        );
        // The same file again: the same id.
        assert_eq!(
            s.reference("d", &tg, f.to_str().unwrap())
                .unwrap()
                .attachment_id,
            r.attachment_id
        );
        // Not a regular file, missing, relative, too large.
        assert_eq!(
            s.reference("d", &tg, dir.to_str().unwrap())
                .unwrap_err()
                .code,
            ApiErrorCode::NotRegularFile
        );
        assert_eq!(
            s.reference("d", &tg, "/nonexistent/x").unwrap_err().code,
            ApiErrorCode::NotFound
        );
        assert!(s.reference("d", &tg, "rel/x").is_err());
        let big = t._tmp.path().join("big");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert_eq!(
            s.reference("d", &tg, big.to_str().unwrap())
                .unwrap_err()
                .code,
            ApiErrorCode::TooLarge
        );
        let u = upload(s, "d", &tg, "u.txt", b"up").await.unwrap();
        let half = s.begin("d", &tg, "h.txt", 4, &sha(b"abcd"), None).unwrap();
        let mut w = s
            .open_write("d", half.attachment_id.as_str(), 0)
            .await
            .unwrap();
        w.sink.write_all(b"ab").await.unwrap();
        w.sink.shutdown().await.unwrap();
        drop(w);

        // A restart keeps everything, the resume point included.
        let cfg = AttachmentConfig {
            dir: Some(s.dir().to_owned()),
            clock: s.cfg.clock.clone(),
            ..AttachmentConfig::default()
        };
        let s2 = AttachmentStore::open(cfg).unwrap();
        assert_eq!(
            s2.resolve(
                "d",
                &tg,
                &[r.attachment_id.clone(), u.attachment_id.clone()]
            )
            .unwrap()
            .len(),
            2
        );
        assert_eq!(
            s2.begin("d", &tg, "h.txt", 4, &sha(b"abcd"), None)
                .unwrap()
                .received,
            2
        );
        // The referenced file removed: expired at send.
        std::fs::remove_file(&f).unwrap();
        let e = s2
            .resolve("d", &tg, &[r.attachment_id.clone()])
            .unwrap_err();
        assert_eq!(
            (e.code, e.details.unwrap()["reason"].as_str()),
            (ApiErrorCode::AttachmentExpired, Some("file_gone"))
        );
    }
}
