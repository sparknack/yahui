//! Attachments for the composer (docs/01-overview/01.07-attachments.md).
//!
//! A picked, dropped or pasted file: `watch.attach_file(path)` (the Mac
//! refers to a file of This Mac in place; anything else is uploaded) or
//! `watch.attach_bytes(name, data)` (a pasted image without a file:
//! always uploaded). Each gives an [`AttachmentHandle`] for its chip:
//! `progress()`, `next()` (the next change), `cancel()` (the remove
//! button while it uploads), `wait()` (the [`AttachmentRecord`] to send).
//! Then `watch.send_prompt_with_attachments(text, [attachment_id…])`.
//! What the composer may attach: `watch.attachment_policy()` (also in the
//! capabilities JSON); `None`: hide "+".
//!
//! Errors (`FfiError::Refused { code }`): `too_large`, `too_many`,
//! `store_full`, `not_supported`, `forbidden` (a read device),
//! `binding_changed` (attach again after the agent restarted),
//! `digest_mismatch`, `not_found`, `permission_denied`,
//! `not_regular_file`, `read_failed` (this device cannot read the file),
//! `cancelled`, `connection_lost`; `FfiError::NoRoute`. A send refused
//! for an attachment: `attachment_unknown`, `attachment_expired`,
//! `attachment_incomplete`.

use crate::agent::ConversationWatch;
use crate::client::YahuiClient;
use crate::error::FfiError;
use crate::rt::Rt;
use std::sync::Arc;
use yahui_client::{
    AttachError, Attachment, AttachmentProgress, AttachmentSource, AttachmentState,
};
use yahui_protocol::attachment::{AttachmentInfo, AttachmentKind};
use yahui_protocol::MachineId;

impl From<AttachError> for FfiError {
    fn from(e: AttachError) -> Self {
        match e {
            AttachError::NoRoute(m) => FfiError::NoRoute {
                machine_id: m.to_string(),
            },
            AttachError::Refused { code, message } => FfiError::Refused {
                code,
                message,
                retry: None,
            },
        }
    }
}

/// A usable attachment: what the chip shows and what the prompt sends.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentRecord {
    pub attachment_id: String,
    /// `upload` (copied into the machine's store) or `reference` (a file
    /// already on the machine, used where it is).
    pub kind: String,
    pub name: String,
    pub size: u64,
    pub mime: Option<String>,
    /// The file on the agent's machine (preview: `files.read`, link scope).
    pub path: String,
}

fn record(i: &AttachmentInfo) -> AttachmentRecord {
    AttachmentRecord {
        attachment_id: i.attachment_id.to_string(),
        kind: match i.kind {
            AttachmentKind::Upload => "upload",
            AttachmentKind::Reference => "reference",
        }
        .into(),
        name: i.name.clone(),
        size: i.size,
        mime: i.mime.clone(),
        path: i.path.clone(),
    }
}

/// Where an attachment is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AttachmentStateRecord {
    /// Reading the file and its digest, or asking the machine.
    Preparing,
    /// Bytes on their way: `sent` of `size`.
    Uploading,
    Ready {
        attachment: AttachmentRecord,
    },
    Failed {
        code: String,
        message: String,
    },
    Cancelled,
}

/// One chip's progress.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentProgressRecord {
    pub name: String,
    pub size: u64,
    pub sent: u64,
    pub state: AttachmentStateRecord,
}

fn progress(p: &AttachmentProgress) -> AttachmentProgressRecord {
    AttachmentProgressRecord {
        name: p.name.clone(),
        size: p.size,
        sent: p.sent,
        state: match &p.state {
            AttachmentState::Preparing => AttachmentStateRecord::Preparing,
            AttachmentState::Uploading => AttachmentStateRecord::Uploading,
            AttachmentState::Ready(i) => AttachmentStateRecord::Ready {
                attachment: record(i),
            },
            AttachmentState::Failed { code, message } => AttachmentStateRecord::Failed {
                code: code.clone(),
                message: message.clone(),
            },
            AttachmentState::Cancelled => AttachmentStateRecord::Cancelled,
        },
    }
}

/// What the composer may attach.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentPolicyRecord {
    /// MIME types the agent takes: "any" is written `*` `/` `*` (no comment terminator in the Swift binding), images `image/` `*`.
    pub mime_types: Vec<String>,
    pub max_bytes: u64,
    pub max_count: u32,
}

/// One attachment being made (a chip).
#[derive(uniffi::Object)]
pub struct AttachmentHandle {
    rt: Arc<Rt>,
    inner: tokio::sync::Mutex<Attachment>,
    cancel: Attachment,
}

#[uniffi::export]
impl AttachmentHandle {
    /// The progress now.
    pub fn progress(&self) -> AttachmentProgressRecord {
        progress(&self.cancel.progress())
    }

    /// The next change; `None` when nothing will change any more.
    pub async fn next(self: Arc<Self>) -> Option<AttachmentProgressRecord> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut a = self.inner.lock().await;
            // A change not handed out yet comes first: an upload that ended before the
            // first call (a small file) must still report Ready, not end the stream at
            // Preparing (otherwise the phone's chip stayed "preparing").
            if let Some(p) = a.unseen().await {
                return Some(progress(&p));
            }
            let p = a.progress();
            if !matches!(
                p.state,
                AttachmentState::Preparing | AttachmentState::Uploading
            ) {
                return None;
            }
            a.changed().await.map(|p| progress(&p))
        })
        .await
        .ok()
        .flatten()
    }

    /// Stops it (the chip's remove button while uploading): the machine
    /// drops what it received.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// The finished attachment.
    pub async fn wait(self: Arc<Self>) -> Result<AttachmentRecord, FfiError> {
        let rt = self.rt.clone();
        let a = self.cancel.clone();
        let i = rt.run(async move { a.wait().await }).await??;
        Ok(record(&i))
    }
}

impl ConversationWatch {
    fn start(&self, source: AttachmentSource) -> Result<Arc<AttachmentHandle>, FfiError> {
        let _g = self.rt().handle().enter();
        let w = self.agent_watch().ok_or_else(|| FfiError::Internal {
            message: "the watch is closed".into(),
        })?;
        let a = w.attach(source).map_err(|_| FfiError::Refused {
            code: "binding_unavailable".into(),
            message: "no agent process is bound to this conversation".into(),
            retry: None,
        })?;
        Ok(Arc::new(AttachmentHandle {
            rt: self.rt().clone(),
            inner: tokio::sync::Mutex::new(a.clone()),
            cancel: a,
        }))
    }
}

#[uniffi::export]
impl ConversationWatch {
    /// Attaches a file of this device (picked or dropped). `trace`: the
    /// latency trace (`attachment.upload`) its upload is part of.
    #[uniffi::method(default(trace = None))]
    pub fn attach_file(&self, path: String, trace: Option<String>) -> Result<Arc<AttachmentHandle>, FfiError> {
        yahui_client::trace::sync_scope(trace.map(Into::into), || {
            self.start(AttachmentSource::Path(path.into()))
        })
    }

    /// Attaches bytes without a file (a pasted image); `name` gives the
    /// type (`image.png`). `trace`: as for `attach_file`.
    #[uniffi::method(default(trace = None))]
    pub fn attach_bytes(
        &self,
        name: String,
        data: Vec<u8>,
        trace: Option<String>,
    ) -> Result<Arc<AttachmentHandle>, FfiError> {
        yahui_client::trace::sync_scope(trace.map(Into::into), || {
            self.start(AttachmentSource::Bytes {
                name,
                data: Arc::new(data),
            })
        })
    }

    /// What the composer may attach now; `None`: nothing (hide "+").
    pub fn attachment_policy(&self) -> Option<AttachmentPolicyRecord> {
        let p = self.agent_watch()?.attachment_policy()?;
        Some(AttachmentPolicyRecord {
            mime_types: p.mime_types,
            max_bytes: p.max_bytes,
            max_count: p.max_count,
        })
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Drops an attachment the machine holds for this device (a removed
    /// chip that was already uploaded). `false`: it was not there.
    pub async fn attachment_abort(
        self: Arc<Self>,
        machine_id: String,
        attachment_id: String,
    ) -> Result<bool, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move { c.attachment_abort(&m, &attachment_id.into()).await })
            .await??;
        Ok(r)
    }
}
