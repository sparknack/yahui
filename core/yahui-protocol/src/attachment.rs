//! The attachment protocol: files and images a chat message refers to
//! (docs/01-overview/01.07-attachments.md).
//!
//! An attachment is a file on the agent's machine that a prompt names by
//! its absolute path. It gets there one of two ways:
//!
//! - **upload** (`attachment.begin` → `attachment.write` → `attachment.finish`):
//!   the bytes travel in the binary stream frames of the forward protocol
//!   (one stream per `attachment.write`, windowed, no base64) and land in
//!   the machine's attachment store (`~/.yahui/attachments/<id>/<name>`);
//! - **reference** (`attachment.reference {path}`): a file that already
//!   exists on the machine, registered where it is (never copied, never
//!   deleted). Only a caller the source knows to be on the same machine may
//!   do this (its own local socket, or a hub's owner socket with the hub's
//!   local link to this source); every device gets `forbidden` and uploads.
//!
//! Either way the client gets an opaque attachment id bound to the target
//! (terminal, conversation, binding token) and to the device that made it.
//! `prompt.submit {attachments: [id…]}` then writes the paths into the text
//! the agent receives (the per-agent syntax lives in
//! `yahui_agents::input`). Every method needs **control** permission.

use crate::agent::{AttachmentId, BindingToken};
use crate::ids::{ConversationId, MachineId, TerminalId};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub use crate::version::{ATTACHMENT, ATTACHMENT_VERSION};

/// `attachment.begin`: start (or resume) an upload.
pub const ATTACHMENT_BEGIN: &str = "attachment.begin";
/// `attachment.write`: open a stream that appends bytes at `offset`.
pub const ATTACHMENT_WRITE: &str = "attachment.write";
/// `attachment.finish`: check the size and digest; the upload is usable.
pub const ATTACHMENT_FINISH: &str = "attachment.finish";
/// `attachment.abort`: drop an upload (or a reference) and its bytes.
pub const ATTACHMENT_ABORT: &str = "attachment.abort";
/// `attachment.reference`: register a file already on the machine.
pub const ATTACHMENT_REFERENCE: &str = "attachment.reference";
/// Every request method of the protocol.
pub const ATTACHMENT_METHODS: [&str; 5] = [
    ATTACHMENT_BEGIN,
    ATTACHMENT_WRITE,
    ATTACHMENT_FINISH,
    ATTACHMENT_ABORT,
    ATTACHMENT_REFERENCE,
];

const MIB: u64 = 1024 * 1024;

/// Largest attachment (an upload or a referenced file).
pub const MAX_BYTES: u64 = 20 * MIB;
/// The line that introduces the attached files' paths in a typed prompt
/// (after the user's text and a blank line; on the same line for an agent
/// whose input takes one line): the model reads what follows as files to
/// open, not as more of the user's words (01.07, "Per-agent syntax").
pub const ATTACHED_FILES_LEAD: &str = "Attached files:";
/// Attachments per message.
pub const MAX_PER_MESSAGE: usize = 10;
/// Bytes of one upload stream in flight: the stream window. `DATA` frames
/// carry at most [`crate::forward::CHUNK_MAX`] (64 KiB) each.
pub const UPLOAD_WINDOW: u32 = crate::forward::WINDOW;
/// A finished upload (or a reference) unused for this long is removed.
pub const IDLE_EXPIRY: Duration = Duration::from_secs(7 * 24 * 3600);
/// An unfinished upload with no bytes for this long is removed.
pub const PENDING_EXPIRY: Duration = Duration::from_secs(3600);
/// The machine's store holds at most this much; the upload unused for the
/// longest time goes first, and an upload that still does not fit is
/// `store_full`.
pub const STORE_MAX_BYTES: u64 = 1024 * MIB;
/// Longest stored file name, in UTF-8 bytes (extension kept).
pub const NAME_MAX_BYTES: usize = 120;
/// How long `attachment.finish` waits for a write stream still open.
pub const FINISH_WAIT: Duration = Duration::from_secs(30);
/// The cleanup period of the source's store.
pub const CLEANUP_INTERVAL: Duration = Duration::from_secs(600);
/// A `mime_types` entry that accepts every file.
pub const ANY_TYPE: &str = "*/*";

/// The conversation an attachment is for: the same binding a prompt names
/// (`prompt.submit`'s target and preconditions).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AttachmentTarget {
    pub terminal_id: TerminalId,
    pub conversation_id: ConversationId,
    pub binding_token: BindingToken,
}

/// `attachment.begin` params. Beginning again with the same target, name,
/// size and digest resumes the unfinished upload of this device (`received`
/// says where to continue) or reuses a finished one (`complete`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentBeginParams {
    pub machine_id: MachineId,
    pub target: AttachmentTarget,
    /// The original file name (a pasted image without one: e.g. `image.png`);
    /// the source stores a sanitised version of it.
    pub name: String,
    pub size: u64,
    /// SHA-256 of the whole content, lowercase hex.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

/// `attachment.begin` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentBeginResult {
    pub attachment_id: AttachmentId,
    /// Bytes the source has: write from here.
    pub received: u64,
    /// The same content is stored already: nothing to write or finish.
    #[serde(default)]
    pub complete: bool,
    /// When finished or reused, what the prompt will refer to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<AttachmentInfo>,
}

/// `attachment.write` params: stream `stream_id` of this connection appends
/// to the upload from `offset`, which must be the `received` the source
/// has. The client sends `DATA` frames and ends with `EOF`; bytes past the
/// declared size reset the stream (`too_large`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentWriteParams {
    pub machine_id: MachineId,
    pub attachment_id: AttachmentId,
    pub offset: u64,
    pub stream_id: u64,
}

/// `attachment.write` result; the stream is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentWriteResult {
    pub stream_id: u64,
    pub offset: u64,
}

/// `attachment.finish` / `attachment.abort` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentIdParams {
    pub machine_id: MachineId,
    pub attachment_id: AttachmentId,
}

/// `attachment.abort` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentAbortResult {
    pub aborted: bool,
}

/// `attachment.reference` params: an absolute path on the machine (the
/// client's own machine: same-machine callers only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentReferenceParams {
    pub machine_id: MachineId,
    pub target: AttachmentTarget,
    pub path: String,
}

/// How an attachment came to the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// Uploaded into the machine's store.
    Upload,
    /// A file that was already there (never copied, never removed).
    Reference,
}

/// A usable attachment (`attachment.finish`, `attachment.reference`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentInfo {
    pub attachment_id: AttachmentId,
    pub kind: AttachmentKind,
    /// The file name the agent sees.
    pub name: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// The absolute path on the machine the prompt will name.
    pub path: String,
}

/// The MIME type of a file from its name's extension (lowercase), for the
/// common types an agent tells apart; `None` when unknown.
pub fn mime_from_name(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "zip" => "application/zip",
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        _ => return None,
    })
}

/// Whether a MIME type is accepted by a list (`*/*`, `image/*` or exact).
pub fn mime_allowed(list: &[String], mime: Option<&str>) -> bool {
    list.iter().any(|m| {
        if m == ANY_TYPE {
            return true;
        }
        let Some(x) = mime else { return false };
        match m.strip_suffix("/*") {
            Some(major) => x.split('/').next() == Some(major),
            None => m == x,
        }
    })
}

/// A lowercase hex SHA-256 (64 hex digits).
pub fn valid_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_rules() {
        assert_eq!(mime_from_name("a.PNG"), Some("image/png"));
        assert_eq!(mime_from_name("noext"), None);
        let any = vec![ANY_TYPE.to_owned()];
        assert!(mime_allowed(&any, None));
        let img = vec!["image/*".to_owned()];
        assert!(mime_allowed(&img, Some("image/png")));
        assert!(!mime_allowed(&img, Some("application/pdf")));
        assert!(!mime_allowed(&img, None));
        assert!(valid_sha256(&"ab".repeat(32)));
        assert!(!valid_sha256(&"AB".repeat(32)));
    }
}
