//! Bodies by reference: a large body is not kept in memory; its
//! [`Locator`] names the record (byte offset and length in the session file),
//! a JSON pointer into it and how the value is rendered to bytes. A content
//! read re-reads that one record and renders it again with the same
//! function, so the bytes are exactly the ones whose size the item stated.
//! Session files are append-only within one generation, so a record at an
//! offset never changes; a rewrite starts a new generation, and the old
//! references then fail `content_stale`.

use base64::Engine as _;
use serde_json::Value;
use yahui_protocol::agent::{
    Body, ContentId, ContentRef, INLINE_MAX_BYTES, PREVIEW_MAX_BYTES,
};

/// How a JSON value becomes body bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Render {
    /// A string as is; an array of content blocks as their texts joined by
    /// newlines; anything else as compact JSON.
    Text,
    /// Pretty-printed JSON.
    Json,
    /// A string that holds JSON (tool arguments): pretty-printed when it
    /// parses, else as is.
    JsonString,
    /// A base64 string, or a `data:` URL holding one, decoded to bytes
    /// (images).
    Base64,
    /// A prompt as the user typed it: [`Render::Text`] with Claude Code's
    /// paste wrapping undone ([`unwrap_pastes`]).
    Prompt,
    /// An agy prompt: [`Render::Text`] with agy's `<USER_REQUEST>` wrapper
    /// and metadata blocks undone ([`crate::agy::unwrap_request`]).
    AgyPrompt,
    /// An agy tool result: [`Render::Text`] without its `Created At:` /
    /// `Completed At:` header lines ([`crate::agy::result_body`]).
    AgyResult,
    /// Claude Code's `/context` report (Markdown) as a
    /// [`yahui_protocol::agent::ContextBreakdown`] in JSON
    /// ([`crate::claude::context_breakdown`]); nothing when it does not read.
    ClaudeContext,
}

impl Render {
    pub fn mime(self) -> &'static str {
        match self {
            Render::Text | Render::Prompt | Render::AgyPrompt | Render::AgyResult => "text/plain; charset=utf-8",
            Render::Json | Render::JsonString | Render::ClaudeContext => "application/json",
            Render::Base64 => "application/octet-stream",
        }
    }
}

/// Where a referenced body lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locator {
    /// Byte offset of the record's line in the session file.
    pub offset: u64,
    /// Length of the line (without the newline).
    pub len: u32,
    /// RFC 6901 pointer into the record.
    pub pointer: String,
    pub render: Render,
    /// Overrides the mime type (images).
    pub mime: Option<String>,
}

/// Texts of content blocks (`[{type:"text", text}]`), the way agents store
/// tool output and messages.
pub fn block_texts(v: &Value) -> Option<String> {
    let arr = v.as_array()?;
    let mut out = String::new();
    let mut any = false;
    for b in arr {
        let t = b
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| b.as_str());
        if let Some(t) = t {
            if any {
                out.push('\n');
            }
            out.push_str(t);
            any = true;
        }
    }
    Some(out)
}

/// Claude Code 2.1.332 records a paste it collapsed in its input box
/// (`[Pasted text #1 +60 lines]`) as `\n\n<pasted_content id="X">\n` + the
/// pasted text + `\n</pasted_content id="X">\n` in the prompt (observed): the
/// wrapping is undone, so the prompt reads as it was pasted. Unmatched tags are left as they are.
pub fn unwrap_pastes(s: &str) -> String {
    const OPEN: &str = "<pasted_content id=\"";
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(OPEN) {
        let after = &rest[i + OPEN.len()..];
        let Some(q) = after.find("\">") else { break };
        let id = &after[..q];
        let close = format!("</pasted_content id=\"{id}\">");
        let body_start = &after[q + 2..];
        let Some(c) = body_start.find(&close) else { break };
        let mut before = &rest[..i];
        before = before.strip_suffix("\n\n").unwrap_or(before);
        let mut body = &body_start[..c];
        body = body.strip_prefix('\n').unwrap_or(body);
        body = body.strip_suffix('\n').unwrap_or(body);
        out.push_str(before);
        out.push_str(body);
        let tail = &body_start[c + close.len()..];
        rest = tail.strip_prefix('\n').unwrap_or(tail);
    }
    out.push_str(rest);
    out
}

/// Renders a value; the same function serves the projection (sizes,
/// previews, inline text) and content reads.
pub fn render(v: &Value, how: Render) -> Vec<u8> {
    match how {
        Render::Text => match v {
            Value::String(s) => s.clone().into_bytes(),
            Value::Array(_) => block_texts(v).unwrap_or_default().into_bytes(),
            Value::Null => Vec::new(),
            other => other.to_string().into_bytes(),
        },
        Render::Prompt => unwrap_pastes(&String::from_utf8_lossy(&render(v, Render::Text))).into_bytes(),
        Render::AgyPrompt => crate::agy::unwrap_request(&String::from_utf8_lossy(&render(v, Render::Text))).into_bytes(),
        Render::AgyResult => crate::agy::result_body(&String::from_utf8_lossy(&render(v, Render::Text))).as_bytes().to_vec(),
        Render::ClaudeContext => crate::claude::context_breakdown(&String::from_utf8_lossy(&render(v, Render::Text)))
            .and_then(|b| serde_json::to_vec(&b).ok())
            .unwrap_or_default(),
        Render::Json => serde_json::to_string_pretty(v)
            .unwrap_or_default()
            .into_bytes(),
        Render::JsonString => match v {
            Value::String(s) => match serde_json::from_str::<Value>(s) {
                Ok(parsed) => serde_json::to_string_pretty(&parsed)
                    .unwrap_or_default()
                    .into_bytes(),
                Err(_) => s.clone().into_bytes(),
            },
            other => serde_json::to_string_pretty(other)
                .unwrap_or_default()
                .into_bytes(),
        },
        Render::Base64 => match v {
            Value::String(s) => base64::engine::general_purpose::STANDARD
                .decode(base64_of(s).as_bytes())
                .unwrap_or_default(),
            _ => Vec::new(),
        },
    }
}

/// The head of a text, cut at a character boundary.
pub fn head(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

/// The first non-empty line, bounded (summaries, errors).
pub fn first_line(s: &str) -> Option<String> {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(head(line, 300).to_owned())
}

/// A body for text the reader already has: inline when it fits, else a
/// reference (the caller registers the locator under `id`).
pub fn body_for(text: &str, id: ContentId, version: &str, mime: &str) -> Body {
    if text.len() as u64 <= INLINE_MAX_BYTES {
        return Body::inline(text);
    }
    let mut b = Body::by_ref(ContentRef {
        id,
        version: version.to_owned(),
        size: text.len() as u64,
        mime: Some(mime.to_owned()),
    });
    b.preview = Some(head(text, PREVIEW_MAX_BYTES).to_owned());
    b
}

/// An inline body for text the source derived itself (a computed diff, a
/// tag's content): cut at the inline limit, and the cut stated.
pub fn bounded(text: &str) -> Body {
    if text.len() as u64 <= INLINE_MAX_BYTES {
        return Body::inline(text);
    }
    let mut b = Body::inline(head(text, INLINE_MAX_BYTES as usize));
    b.truncated = Some(yahui_protocol::agent::SourceTruncation {
        by: Some("yahui".into()),
        limit: Some("32 KiB".into()),
    });
    b
}

/// The base64 of an image value: the string itself, or what follows the
/// comma of a base64 `data:` URL (`data:image/png;base64,…`); a `data:` URL
/// that is not base64 holds none.
fn base64_of(s: &str) -> &str {
    match s.strip_prefix("data:") {
        None => s,
        Some(rest) => match rest.split_once(',') {
            Some((head, data)) if head.ends_with(";base64") => data,
            _ => "",
        },
    }
}

/// The pixel size an image value (base64, or a `data:` URL holding it)
/// states in its header: [`crate::image::base64_size`], which decodes a few
/// bytes where the header lies, never the image.
pub fn image_size(v: &Value) -> Option<(u32, u32)> {
    crate::image::base64_size(base64_of(v.as_str()?))
}

/// The media type a `data:` URL names (`data:image/png;base64,…` →
/// `image/png`); none for any other string or an empty type.
pub fn data_url_mime(s: &str) -> Option<&str> {
    let head = s.strip_prefix("data:")?.split_once(',')?.0;
    let mime = head.split(';').next()?;
    (!mime.is_empty()).then_some(mime)
}

/// Reads a JSON pointer, tolerating a missing value.
pub fn at<'a>(v: &'a Value, pointer: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    if pointer.is_empty() {
        return v;
    }
    v.pointer(pointer).unwrap_or(&NULL)
}

/// Escapes one pointer segment (RFC 6901).
pub fn seg(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn render_text_joins_blocks_and_keeps_strings() {
        assert_eq!(render(&json!("a"), Render::Text), b"a");
        let pasted = "\n\n<pasted_content id=\"ab12\">\nline 1\nline 2\n</pasted_content id=\"ab12\">\n";
        assert_eq!(render(&json!(pasted), Render::Prompt), b"line 1\nline 2");
        let typed = "see \n\n<pasted_content id=\"c\">\nX\n</pasted_content id=\"c\">\n and more";
        assert_eq!(unwrap_pastes(typed), "see X and more");
        assert_eq!(unwrap_pastes("<pasted_content id=\"z\">open only"), "<pasted_content id=\"z\">open only");
        let blocks = json!([{"type":"text","text":"x"},{"type":"image"},{"type":"text","text":"y"}]);
        assert_eq!(render(&blocks, Render::Text), b"x\ny");
        assert_eq!(render(&json!({"a":1}), Render::Text), br#"{"a":1}"#);
    }

    #[test]
    fn base64_decodes_a_string_or_a_data_url() {
        assert_eq!(render(&json!("aGk="), Render::Base64), b"hi");
        assert_eq!(render(&json!("data:image/png;base64,aGk="), Render::Base64), b"hi");
        assert!(render(&json!("data:text/plain,hi"), Render::Base64).is_empty());
        assert!(render(&json!("https://example.com/a.png"), Render::Base64).is_empty());
        assert_eq!(data_url_mime("data:image/webp;base64,aGk="), Some("image/webp"));
        assert_eq!(data_url_mime("data:;base64,aGk="), None);
        assert_eq!(data_url_mime("aGk="), None);
    }

    #[test]
    fn json_string_pretty_prints_when_it_parses() {
        let v = json!("{\"cmd\":\"ls\"}");
        assert_eq!(
            String::from_utf8(render(&v, Render::JsonString)).unwrap(),
            "{\n  \"cmd\": \"ls\"\n}"
        );
        assert_eq!(render(&json!("not json"), Render::JsonString), b"not json");
    }

    #[test]
    fn body_tiers_by_bytes() {
        let small = body_for("hi", "c1".into(), "g", "text/plain");
        assert_eq!(small.text.as_deref(), Some("hi"));
        let big = "é".repeat(20_000); // 40 000 bytes
        let b = body_for(&big, "c2".into(), "g", "text/plain");
        assert!(b.text.is_none());
        assert_eq!(b.content.as_ref().unwrap().size, 40_000);
        assert!(b.preview.as_ref().unwrap().len() <= PREVIEW_MAX_BYTES);
        assert!(b.is_valid());
    }
}
