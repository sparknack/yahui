//! Bodies, content references, content blocks and chunked reads.
//!
//! Tiering is by bytes: a body of at most [`INLINE_MAX_BYTES`] may travel
//! inline; anything larger, and folded detail (tool input/output, hook
//! output, summaries), travels as a [`ContentRef`] read in chunks of at most
//! [`CHUNK_MAX_BYTES`]. The wire carries byte sizes only; line counts are
//! known after loading.

use super::{AttachmentId, ContentId};
use crate::ids::{ConversationId, MachineId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Largest body that may be sent inline (one chunk).
pub const INLINE_MAX_BYTES: u64 = 32 * 1024;
/// Largest chunk of one `agent.content.read`.
pub const CHUNK_MAX_BYTES: u64 = 32 * 1024;
/// Largest preview of a referenced body, and of the generic fallback.
pub const PREVIEW_MAX_BYTES: usize = 2 * 1024;
/// Lines of the generic fallback preview.
pub const PREVIEW_MAX_LINES: usize = 6;

/// An immutable body version. A changed body gets a new `version`; reading a
/// version that is no longer current fails with `content_stale`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentRef {
    pub id: ContentId,
    pub version: String,
    /// Size in bytes.
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

/// How the source cut the content itself (stated as a fact, never guessed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceTruncation {
    /// Who cut it ("Bash", "Codex").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The limit in the source's own words ("30000 characters").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
}

/// A text body: inline (`text`) or by reference (`content`, optional
/// `preview`). Exactly one of `text` and `content` is present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentRef>,
    /// Bounded head (at most [`PREVIEW_MAX_BYTES`]) of a referenced body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<SourceTruncation>,
}

impl Body {
    pub fn inline(text: impl Into<String>) -> Self {
        Body {
            text: Some(text.into()),
            content: None,
            preview: None,
            truncated: None,
        }
    }

    pub fn by_ref(content: ContentRef) -> Self {
        Body {
            text: None,
            content: Some(content),
            preview: None,
            truncated: None,
        }
    }

    /// Size in bytes of the whole body.
    pub fn size(&self) -> u64 {
        match (&self.text, &self.content) {
            (Some(t), _) => t.len() as u64,
            (None, Some(c)) => c.size,
            (None, None) => 0,
        }
    }

    /// Exactly one form, inline text within the limit, preview within its bound.
    pub fn is_valid(&self) -> bool {
        match (&self.text, &self.content) {
            (Some(t), None) => t.len() as u64 <= INLINE_MAX_BYTES && self.preview.is_none(),
            (None, Some(_)) => self
                .preview
                .as_ref()
                .is_none_or(|p| p.len() <= PREVIEW_MAX_BYTES),
            _ => false,
        }
    }
}

/// Display tier of a body by its byte size (design P0-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeTier {
    /// At most 32 KiB: shown whole.
    Whole,
    /// At most 1 MiB: head and tail, more pages on demand.
    HeadTail,
    /// At most 10 MiB: viewer only.
    ViewerOnly,
    /// Larger: open on its machine or download.
    TooLarge,
}

impl SizeTier {
    pub fn of(size: u64) -> SizeTier {
        const MIB: u64 = 1024 * 1024;
        if size <= INLINE_MAX_BYTES {
            SizeTier::Whole
        } else if size <= MIB {
            SizeTier::HeadTail
        } else if size <= 10 * MIB {
            SizeTier::ViewerOnly
        } else {
            SizeTier::TooLarge
        }
    }
}

/// An image or other medium.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaBlock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Where it lives on the session's machine, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Size in bytes, when known (an attachment Yahui sent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Set on a prompt Yahui sent with an attachment (preview it from
    /// `path` with `files.read`, link scope).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<AttachmentId>,
}

/// A non-image file: attachment, resource or generated file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBlock {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Set on a prompt Yahui sent with an uploaded attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<AttachmentId>,
}

/// One content block of a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// Markdown (answers) or plain text (prompts).
    Text {
        body: Body,
    },
    Image(MediaBlock),
    File(FileBlock),
    /// An @-mention of a file, directory or symbol.
    Mention {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// Pasted content, folded by default.
    Paste {
        body: Body,
    },
    /// A slash command that prompts the model ("/review src").
    Command {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
    },
    /// A link to a resource (opened only on an explicit tap).
    Link {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

impl Block {
    pub fn text(s: impl Into<String>) -> Self {
        Block::Text {
            body: Body::inline(s),
        }
    }
}

/// `agent.content.read` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentReadParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
    pub content_id: ContentId,
    pub version: String,
    pub offset: u64,
    /// At most [`CHUNK_MAX_BYTES`].
    pub max_bytes: u64,
}

/// `agent.content.read` result. Offsets are bytes; `data_base64` may end in
/// the middle of a UTF-8 sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentReadResult {
    pub offset: u64,
    pub data_base64: String,
    pub next_offset: u64,
    pub eof: bool,
    pub size: u64,
}

/// A bounded, read-only preview of raw JSON for the generic fallback: pretty
/// printed, values of secret-like keys replaced with "hidden", at most
/// [`PREVIEW_MAX_LINES`] lines and [`PREVIEW_MAX_BYTES`] bytes.
pub fn fallback_preview(raw: &Value) -> String {
    fn masked(v: &Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, v)| {
                        if is_secret_key(k) {
                            (k.clone(), Value::String("hidden".into()))
                        } else {
                            (k.clone(), masked(v))
                        }
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(masked).collect()),
            other => other.clone(),
        }
    }
    let text = serde_json::to_string_pretty(&masked(raw)).unwrap_or_default();
    let mut out = String::new();
    for (i, line) in text.lines().take(PREVIEW_MAX_LINES).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    if out.len() > PREVIEW_MAX_BYTES {
        let mut cut = PREVIEW_MAX_BYTES;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}

/// Keys whose values never appear in a preview.
pub fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [
        "secret",
        "password",
        "token",
        "signature",
        "encrypted",
        "api_key",
        "apikey",
        "authorization",
        "credential",
        "cookie",
    ]
    .iter()
    .any(|s| k.contains(s))
}
