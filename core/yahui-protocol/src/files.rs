//! The files protocol: read-only browsing of a machine's files for the
//! right-side file panel, for file links in messages and for path fields
//! (docs/01-overview/01.04-files.md).
//!
//! Every request names a machine and a [`FileScope`]: a workspace (paths are
//! relative to its checkout directory, which the source takes from its own
//! catalog) or a link (absolute paths on that machine: a link in a message of
//! a terminal/conversation, or a path typed into a path field; control
//! devices only, unless the path lies inside a workspace root). Every answer
//! carries the [`FileRoot`] it answered for, so a client that moved on can
//! drop a late answer.
//!
//! Methods: `files.list` (a directory and its descendants breadth-first to
//! a depth, within an entry budget; each level cursor-paged), `files.stat`,
//! `files.resolve` (a link as written in a message), `files.check` (which of
//! a message's paths exist, and what they are), `files.read` (ranged
//! chunks, text decoded on the source), `files.watch` (a change notice
//! for one open file or directory, polled on the source) and `files.stream`
//! (a byte range of an audio or video file, carried as the forward
//! protocol's stream frames).
//!
//! Errors are [`crate::ApiError`]s: the files codes (`not_found`, `deleted`,
//! `permission_denied`, `too_large`, `binary`, `not_regular_file`,
//! `not_directory`, `outside_root`, `root_gone`, `not_media`) and the shared
//! ones (`forbidden`, `target_stale`, `runtime_offline`, `revision_conflict`,
//! `resource_limit`, `protocol_unavailable`).

use crate::ids::{ConversationId, MachineId, Seq, TerminalId, WatchId, WorkspaceId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

pub use crate::version::{FILES, FILES_VERSION};

pub const FILES_LIST: &str = "files.list";
pub const FILES_STAT: &str = "files.stat";
pub const FILES_RESOLVE: &str = "files.resolve";
pub const FILES_READ: &str = "files.read";
pub const FILES_WATCH: &str = "files.watch";
pub const FILES_STREAM: &str = "files.stream";
pub const FILES_CHECK: &str = "files.check";
/// `watch.event` type of a change notice (data: [`FileChanged`]).
pub const FILES_CHANGED: &str = "files.changed";

/// Every request method of the protocol.
pub const FILES_METHODS: [&str; 7] = [
    FILES_LIST,
    FILES_STAT,
    FILES_RESOLVE,
    FILES_CHECK,
    FILES_READ,
    FILES_WATCH,
    FILES_STREAM,
];

/// Largest file the text (or image) view reads; larger: `too_large`.
pub const VIEW_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Largest chunk of one `files.read` (well under the 4 MiB frame limit even
/// when every byte of text needs a JSON escape).
pub const CHUNK_MAX_BYTES: u64 = 256 * 1024;
/// Default and largest number of entries of one directory in one
/// `files.list` answer (the rest: `next_cursor`).
pub const DIR_PAGE_MAX: u32 = 500;
/// Entries of one whole `files.list` answer, over every directory in it
/// (about 200 KiB of JSON: the first paint stays fast over a relay).
pub const LIST_BUDGET: u32 = 2000;
/// Default `depth` of `files.list`: the directory and two levels below.
pub const LIST_DEPTH_DEFAULT: u32 = 3;
/// Largest `depth` of `files.list`.
pub const LIST_DEPTH_MAX: u32 = 8;
/// Directories that are listed but never descended into by a deep
/// `files.list` (only when asked for themselves): VCS data, dependency and
/// build output, virtual environments, caches.
pub const HEAVY_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    ".build",
    "DerivedData",
    "Pods",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    ".gradle",
    ".next",
    ".nuxt",
    ".cache",
    ".terraform",
    "vendor",
    "zig-cache",
    ".zig-cache",
    "_build",
    "bazel-out",
];

/// Whether a deep listing skips descending into a directory of this name.
pub fn is_heavy_dir(name: &str) -> bool {
    HEAVY_DIRS.contains(&name)
}
/// Watches one connection may hold.
pub const WATCHES_MAX: usize = 64;
/// `files.stream` streams one source connection may hold open (each holds the
/// file open; a hub's link carries all of its clients').
pub const FILE_STREAMS_MAX: usize = 64;
/// How often the source checks the watched paths.
pub const WATCH_POLL_MS: u64 = 2000;
/// Bytes the source inspects to tell text, image, media and binary apart.
pub const SNIFF_BYTES: usize = 8192;

/// Where a path lives.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileScope {
    /// The workspace's checkout directory (its worktree's `checkout_path`;
    /// without a worktree, the cwd of its first pane's terminal). Paths are
    /// relative to it; `""` is the root itself.
    Workspace { workspace_id: WorkspaceId },
    /// Absolute paths on this machine: a link in a message of a terminal (or
    /// conversation), whose id must then be known, or a path typed into a
    /// path field (neither id). Outside every workspace root this needs
    /// control permission (the same reach as the terminal).
    Link {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal_id: Option<TerminalId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation_id: Option<ConversationId>,
    },
}

/// The root an answer is for: the scope as requested plus, for a workspace,
/// the canonical directory it resolved to. A client compares it with what it
/// shows now and drops an answer for anything else.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileRoot {
    pub scope: FileScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

open_enum! {
    /// What a path is.
    pub enum EntryKind {
        File => "file",
        Dir => "dir",
        Symlink => "symlink",
        /// FIFO, socket, device.
        Other => "other",
        /// A symlink whose target does not exist (`target_kind` only).
        Missing => "missing",
    }
}

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    /// The file name (lossy UTF-8 for names that are not UTF-8).
    pub name: String,
    pub kind: EntryKind,
    /// A symlink's target: `file`, `dir`, `other` or `missing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<EntryKind>,
    /// A symlink whose target leaves the root (the tree does not follow it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_root: bool,
    /// Files (and symlinks to files): the size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Modification time, Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
    /// The name starts with a dot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Directories (and symlinks to directories inside the root) in a
    /// `files.list` answer: whether the answer carries their entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Children>,
}

open_enum! {
    /// Whether a `files.list` answer carries a directory's entries.
    pub enum Children {
        /// All of them (a [`DirListing`] without `next_cursor`).
        Loaded => "loaded",
        /// The first page (a [`DirListing`] with `next_cursor`).
        Partial => "partial",
        /// None: below `depth` or past the budget; list it to load.
        NotLoaded => "not_loaded",
        /// None: a heavy directory ([`HEAVY_DIRS`]), or a symlink; listed
        /// only when asked for itself.
        Skipped => "skipped",
    }
}

/// One directory of a `files.list` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirListing {
    /// Normalized (relative for a workspace scope, `""` the root).
    pub path: String,
    /// The directory's revision (changes when entries are added or removed).
    pub revision: String,
    /// The page after `cursor` (the first page for descendants).
    pub entries: Vec<DirEntry>,
    /// Entries in the whole directory.
    pub total: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `files.list` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    /// Relative to the root for a workspace scope (`""`: the root); absolute
    /// for a link scope.
    #[serde(default)]
    pub path: String,
    /// `next_cursor` of an earlier answer for this directory: the directory
    /// alone is listed from there (`depth` is ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Entries of each directory: at most [`DIR_PAGE_MAX`] (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Levels: 1 the directory alone, 2 also its subdirectories, …;
    /// default [`LIST_DEPTH_DEFAULT`], at most [`LIST_DEPTH_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
}

/// `files.list` result: the directory first, then its descendants
/// breadth-first (each level in the order of the entries) until `depth` or
/// [`LIST_BUDGET`] entries. Entries are sorted directories first (symlinks to
/// directories count as directories), then by name ignoring case, then
/// exactly, so a cursor stays valid while entries come and go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListResult {
    pub root: FileRoot,
    /// `dirs[0]` is the requested directory.
    pub dirs: Vec<DirListing>,
}

/// `files.stat` params. `revision`: the revision the client saw; a path
/// missing now is then `deleted` instead of `not_found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesStatParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

/// A path's current facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub kind: EntryKind,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
    /// Opaque; changes when the file's content (a directory's entries) may
    /// have changed (mtime, size, inode).
    pub revision: String,
}

/// `files.stat` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesStatResult {
    pub root: FileRoot,
    pub path: String,
    #[serde(flatten)]
    pub stat: FileStat,
}

/// `files.resolve` params: a link target as written in a message
/// (`path`, `path:line`, `path:line:col`, `path#L12`, `path#L12C3`,
/// `path#L12-L20`, `file://…`, `~/…`). Relative links resolve against the
/// terminal's (conversation's) cwd when one is given, else the workspace
/// root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesResolveParams {
    pub machine_id: MachineId,
    pub link: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<ConversationId>,
}

/// `files.resolve` result. `scope` + `path` are what to pass to
/// `files.read` / `files.list`: a workspace scope with a relative path when
/// the target lies inside a workspace root (the given workspace first, else
/// the deepest root containing it), else a link scope with the absolute path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesResolveResult {
    pub root: FileRoot,
    pub scope: FileScope,
    pub path: String,
    /// The canonical absolute path.
    pub absolute: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(flatten)]
    pub stat: FileStat,
}

/// Links one `files.check` may name (more: `invalid_params`).
pub const CHECK_LINKS_MAX: usize = 64;

/// `files.check` params: paths as a message writes them (the forms of
/// [`FilesResolveParams::link`]), each resolved as `files.resolve` resolves
/// it, with the same origin and the same reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesCheckParams {
    pub machine_id: MachineId,
    /// At most [`CHECK_LINKS_MAX`].
    pub links: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<ConversationId>,
}

open_enum! {
    /// What a checked link is, as the viewer would show it.
    pub enum LinkKind {
        /// An image signature `files.read` reads as `image`, or an SVG
        /// document (`image/svg+xml`).
        Image => "image",
        /// A media signature with a `video/…` type.
        Video => "video",
        /// A media signature with an `audio/…` type.
        Audio => "audio",
        Text => "text",
        /// Any other regular file (`files.read` says `binary`).
        Other => "other",
        Dir => "dir",
    }
}

/// A link of a `files.check` that exists and that the caller may open.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckedLink {
    /// As given in `links`.
    pub link: String,
    pub kind: LinkKind,
    /// Bytes (0 for a directory).
    pub size: u64,
}

/// `files.check` result: the links that exist and that the caller may open,
/// in the order given, each once. A link not listed is missing, out of
/// reach, or not a regular file or directory; the answer does not say which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesCheckResult {
    pub found: Vec<CheckedLink>,
}

open_enum! {
    /// How `files.read` delivers a file.
    pub enum ReadKind {
        /// Decoded text in `text` (UTF-8 on the wire).
        Text => "text",
        /// Bytes in `data_base64`, with `mime`.
        Image => "image",
        /// Audio or video (`mime`). The answer carries the facts only, with no
        /// `text` and no `data_base64`, `next_offset == offset` and `eof: true`.
        /// The bytes come only through `files.stream`. [`VIEW_MAX_BYTES`] does
        /// not apply. A read of a Git version never answers it (a media blob
        /// stays `binary`).
        Media => "media",
    }
}

/// `files.read` params. `revision`: the revision of the chunks read so far
/// (absent on the first read); a changed file is `revision_conflict`, a
/// vanished one `deleted`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    pub path: String,
    #[serde(default)]
    pub offset: u64,
    /// At most [`CHUNK_MAX_BYTES`] (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Which version to read (absent: the work tree). A Git version
    /// (`index`, `head`, `merge_base`, `commit`) needs the `git` protocol and
    /// a workspace scope; its `revision` is the blob's object id, and a side
    /// that does not exist (an added or deleted file) is `not_found`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<crate::git::FileVersion>,
}

/// `files.read` result. Offsets are bytes of the file. A text chunk ends on
/// a character boundary (`next_offset` may be less than `offset + max_bytes`)
/// and never includes the byte-order mark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadResult {
    pub root: FileRoot,
    pub path: String,
    pub kind: ReadKind,
    /// Text: `utf-8`, `utf-16le` or `utf-16be`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Image: `image/png`, …. Text: `image/svg+xml` when the text is an
    /// SVG document (the file stays text; a client may draw it as an image).
    /// Media: `video/mp4`, `audio/mpeg`, … (always present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
    pub revision: String,
    pub offset: u64,
    pub next_offset: u64,
    pub eof: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Invalid sequences in this chunk were replaced with U+FFFD.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// The version read, when the request named a Git version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<crate::git::FileVersion>,
    /// The commit a `head` / `merge_base` / `commit` version resolved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Image, on the chunk that starts at offset 0: the size the image is
    /// drawn at, in pixels, as its header states it (PNG, JPEG with its EXIF
    /// quarter turn, GIF, WebP: `yahui_agents::image`). Absent on later
    /// chunks, for other image formats, for text (an SVG included), and when
    /// the header does not read. Both sides are present or neither is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// `files.stream` params: bytes `offset .. offset + length` (to the end when
/// `length` is absent; clamped to the end) of a file `files.read` called
/// `media`, at the revision it gave. The bytes come on stream `stream_id` of
/// this connection (the forward protocol's stream frames): chosen by the
/// sender, unused on this connection (`invalid_params`); a hub replaces it
/// with its own on its link to the source.
///
/// Checked before the answer, as for `files.read`: scope, reach, symlinks,
/// a regular file, the revision (`revision_conflict` with
/// `details.revision`, `deleted`), then the first bytes must be media
/// (`not_media` with `details.kind`). `offset > size` is `invalid_params`
/// (`details.size`). More than [`FILE_STREAMS_MAX`] open on one connection
/// is `resource_limit` (`details.max_streams`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesStreamParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    pub path: String,
    /// The `revision` of the `files.read` that said `media`.
    pub revision: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
    pub stream_id: u64,
}

/// `files.stream` result; the stream is open. The source sends `DATA` only
/// after this answer, only while the window has room, and `EOF` after
/// `length` bytes (at once when `length` is 0). A file that ends before
/// that (it shrank) resets the stream with `changed`. The receiver ends it
/// early with `RESET closed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesStreamResult {
    pub root: FileRoot,
    pub path: String,
    pub stream_id: u64,
    pub mime: String,
    pub size: u64,
    pub revision: String,
    pub offset: u64,
    /// Bytes the stream carries before its `EOF`.
    pub length: u64,
}

/// `files.watch` params: one open file or directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWatchParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    #[serde(default)]
    pub path: String,
}

/// `files.watch` result: the state now; `files.changed` follows each change
/// (in `watch.event`, closed with `watch.close` like other watches). The
/// watch ends with `watch.closed {reason}`: `root_gone`, `target_stale`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub root: FileRoot,
    pub path: String,
    /// Absent: the path does not exist (now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat: Option<FileStat>,
}

/// `files.changed` data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChanged {
    pub root: FileRoot,
    pub path: String,
    /// Absent: the path is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat: Option<FileStat>,
}

/// A link target split into the path and its position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLink {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// Splits `path:line[:col]`, `path#L<line>[C<col>][-L<n>]` and `file://`
/// URIs (percent-decoded). Returns every reading, most specific first: a
/// file named `a:3` is still found by its whole name (the caller tries each
/// until one exists).
pub fn parse_link(link: &str) -> Vec<ParsedLink> {
    let mut s = link.trim().to_owned();
    if let Some(rest) = s.strip_prefix("file://") {
        // `file:///abs` or `file://localhost/abs`.
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        s = percent_decode(rest);
    }
    let whole = ParsedLink {
        path: s.clone(),
        line: None,
        column: None,
    };
    let mut out = Vec::new();
    // `#L12`, `#L12C3`, `#L12-L20`, `#L12-20`.
    if let Some((p, frag)) = s.rsplit_once('#') {
        if let Some(f) = frag.strip_prefix('L') {
            let f = f.split('-').next().unwrap_or("");
            let (l, c) = match f.split_once('C') {
                Some((l, c)) => (l, Some(c)),
                None => (f, None),
            };
            if let Ok(line) = l.parse::<u32>() {
                let column = c.and_then(|c| c.parse::<u32>().ok());
                if !p.is_empty() && (c.is_none() || column.is_some()) {
                    out.push(ParsedLink {
                        path: p.to_owned(),
                        line: Some(line),
                        column,
                    });
                }
            }
        }
    }
    // `path:12:3`, `path:12`, and a trailing `:` some tools print.
    let t = s.strip_suffix(':').unwrap_or(&s);
    let parts: Vec<&str> = t.rsplitn(3, ':').collect();
    let num = |x: &str| {
        (!x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
            .then(|| x.parse::<u32>().ok())
            .flatten()
    };
    if parts.len() == 3 {
        if let (Some(c), Some(l)) = (num(parts[0]), num(parts[1])) {
            if !parts[2].is_empty() {
                out.push(ParsedLink {
                    path: parts[2].to_owned(),
                    line: Some(l),
                    column: Some(c),
                });
            }
        }
    }
    if parts.len() >= 2 {
        if let Some(l) = num(parts[0]) {
            let p = &t[..t.len() - parts[0].len() - 1];
            if !p.is_empty() {
                out.push(ParsedLink {
                    path: p.to_owned(),
                    line: Some(l),
                    column: None,
                });
            }
        }
    }
    out.push(whole);
    out.dedup();
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(h) = h {
                out.push(h);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(s: &str) -> (String, Option<u32>, Option<u32>) {
        let p = parse_link(s).remove(0);
        (p.path, p.line, p.column)
    }

    #[test]
    fn links_split_into_path_and_position() {
        assert_eq!(first("src/a.rs"), ("src/a.rs".into(), None, None));
        assert_eq!(first("src/a.rs:12"), ("src/a.rs".into(), Some(12), None));
        assert_eq!(
            first("src/a.rs:12:3"),
            ("src/a.rs".into(), Some(12), Some(3))
        );
        assert_eq!(first("src/a.rs:12:"), ("src/a.rs".into(), Some(12), None));
        assert_eq!(first("src/a.rs#L7"), ("src/a.rs".into(), Some(7), None));
        assert_eq!(
            first("src/a.rs#L7C2"),
            ("src/a.rs".into(), Some(7), Some(2))
        );
        assert_eq!(first("src/a.rs#L7-L9"), ("src/a.rs".into(), Some(7), None));
        assert_eq!(
            first("file:///tmp/a%20b.log"),
            ("/tmp/a b.log".into(), None, None)
        );
        assert_eq!(first("~/.config/x"), ("~/.config/x".into(), None, None));
        // The whole text is always the last reading.
        let all = parse_link("a:3");
        assert_eq!(all.last().unwrap().path, "a:3");
        assert_eq!(all[0].path, "a");
    }

    #[test]
    fn scope_and_kinds_encode() {
        let s = FileScope::Workspace {
            workspace_id: "w_1".into(),
        };
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!({"kind": "workspace", "workspace_id": "w_1"})
        );
        let l: FileScope =
            serde_json::from_value(serde_json::json!({"kind": "link", "terminal_id": "t_1"}))
                .unwrap();
        assert_eq!(
            l,
            FileScope::Link {
                terminal_id: Some("t_1".into()),
                conversation_id: None
            }
        );
        let k: EntryKind = serde_json::from_value(serde_json::json!("door")).unwrap();
        assert_eq!(k, EntryKind::Unknown("door".into()));
    }

    /// A path field's scope: a link with neither origin is `{"kind":"link"}`
    /// both ways.
    #[test]
    fn a_link_scope_without_origin_is_just_its_kind() {
        let none = FileScope::Link {
            terminal_id: None,
            conversation_id: None,
        };
        let wire = serde_json::json!({"kind": "link"});
        assert_eq!(serde_json::to_value(&none).unwrap(), wire);
        assert_eq!(serde_json::from_value::<FileScope>(wire).unwrap(), none);
    }

    /// An audio or video file: `files.read` answers `kind: "media"` with
    /// the facts only.
    #[test]
    fn a_media_read_is_its_kind_and_facts_only() {
        assert_eq!(
            serde_json::to_value(ReadKind::Media).unwrap(),
            serde_json::json!("media")
        );
        assert_eq!(
            serde_json::from_value::<ReadKind>(serde_json::json!("media")).unwrap(),
            ReadKind::Media
        );
        let wire = serde_json::json!({
            "root": {"scope": {"kind": "workspace", "workspace_id": "w_1"}, "dir": "/Users/example/project"},
            "path": "out/demo.mp4", "kind": "media", "mime": "video/mp4", "size": 178200482u64,
            "mtime_ms": 1765800000000i64, "revision": "r1", "offset": 0, "next_offset": 0, "eof": true
        });
        let r: FilesReadResult = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(r.kind, ReadKind::Media);
        assert_eq!(r.mime.as_deref(), Some("video/mp4"));
        assert_eq!((r.offset, r.next_offset, r.eof), (0, 0, true));
        assert_eq!((r.text.as_deref(), r.data_base64.as_deref()), (None, None));
        assert_eq!(serde_json::to_value(&r).unwrap(), wire);
    }

    /// An image's first chunk states the size its header gives; a later
    /// chunk carries neither side.
    #[test]
    fn an_image_first_chunk_carries_its_size_and_later_chunks_omit_it() {
        let first = serde_json::json!({
            "root": {"scope": {"kind": "link", "conversation_id": "conv-1"}},
            "path": "/Users/example/shots/plot.png", "kind": "image", "mime": "image/png",
            "size": 921600, "revision": "r-1a2b", "offset": 0, "next_offset": 262144,
            "eof": false, "data_base64": "iVBORw0KGgo=", "width": 1600, "height": 900
        });
        let r: FilesReadResult = serde_json::from_value(first.clone()).unwrap();
        assert_eq!((r.width, r.height), (Some(1600), Some(900)));
        assert_eq!(serde_json::to_value(&r).unwrap(), first);

        let later = FilesReadResult {
            offset: 262144,
            next_offset: 524288,
            width: None,
            height: None,
            ..r
        };
        let wire = serde_json::to_value(&later).unwrap();
        assert!(wire.get("width").is_none() && wire.get("height").is_none(), "{wire}");
        let back: FilesReadResult = serde_json::from_value(wire).unwrap();
        assert_eq!(back, later);
    }

    #[test]
    fn files_stream_is_a_files_method() {
        assert_eq!(FILES_STREAM, "files.stream");
        assert!(FILES_METHODS.contains(&"files.stream"), "{FILES_METHODS:?}");
    }

    /// `files.check` names links as written and answers the found ones
    /// with their kind and size only.
    #[test]
    fn check_round_trips() {
        assert!(FILES_METHODS.contains(&FILES_CHECK));
        let p: FilesCheckParams = serde_json::from_value(serde_json::json!({
            "machine_id": "machine-a", "links": ["out/a.png", "~/b.mp4:3"], "terminal_id": "t1"
        }))
        .unwrap();
        assert_eq!(p.links, ["out/a.png", "~/b.mp4:3"]);
        assert_eq!(p.workspace_id, None);
        let r = FilesCheckResult {
            found: vec![CheckedLink {
                link: "out/a.png".into(),
                kind: LinkKind::Image,
                size: 12,
            }],
        };
        let wire = serde_json::to_value(&r).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"found": [{"link": "out/a.png", "kind": "image", "size": 12}]})
        );
        assert_eq!(serde_json::from_value::<FilesCheckResult>(wire).unwrap(), r);
        for k in ["image", "video", "audio", "text", "other", "dir"] {
            let v: LinkKind = serde_json::from_value(serde_json::json!(k)).unwrap();
            assert_eq!(serde_json::to_value(&v).unwrap(), k);
        }
    }

    /// `length` absent: to the end of the file; `offset` defaults to 0.
    #[test]
    fn stream_params_round_trip_with_and_without_length() {
        let to_end = FilesStreamParams {
            machine_id: "machine-a".into(),
            scope: FileScope::Workspace {
                workspace_id: "w_1".into(),
            },
            path: "out/demo.mp4".into(),
            revision: "r1".into(),
            offset: 65536,
            length: None,
            stream_id: 7,
        };
        let wire = serde_json::json!({
            "machine_id": "machine-a", "scope": {"kind": "workspace", "workspace_id": "w_1"},
            "path": "out/demo.mp4", "revision": "r1", "offset": 65536, "stream_id": 7
        });
        assert_eq!(serde_json::to_value(&to_end).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<FilesStreamParams>(wire).unwrap(),
            to_end
        );

        let range = FilesStreamParams {
            offset: 0,
            length: Some(2),
            ..to_end.clone()
        };
        let wire = serde_json::json!({
            "machine_id": "machine-a", "scope": {"kind": "workspace", "workspace_id": "w_1"},
            "path": "out/demo.mp4", "revision": "r1", "offset": 0, "length": 2, "stream_id": 7
        });
        assert_eq!(serde_json::to_value(&range).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<FilesStreamParams>(wire).unwrap(),
            range
        );

        let from_start: FilesStreamParams = serde_json::from_value(serde_json::json!({
            "machine_id": "machine-a", "scope": {"kind": "workspace", "workspace_id": "w_1"},
            "path": "out/demo.mp4", "revision": "r1", "stream_id": 7
        }))
        .unwrap();
        assert_eq!((from_start.offset, from_start.length), (0, None));
    }

    #[test]
    fn stream_result_round_trips() {
        let r = FilesStreamResult {
            root: FileRoot {
                scope: FileScope::Workspace {
                    workspace_id: "w_1".into(),
                },
                dir: Some("/Users/example/project".into()),
            },
            path: "out/demo.mp4".into(),
            stream_id: 7,
            mime: "video/mp4".into(),
            size: 178200482,
            revision: "r1".into(),
            offset: 65536,
            length: 178134946,
        };
        let wire = serde_json::json!({
            "root": {"scope": {"kind": "workspace", "workspace_id": "w_1"}, "dir": "/Users/example/project"},
            "path": "out/demo.mp4", "stream_id": 7, "mime": "video/mp4", "size": 178200482u64,
            "revision": "r1", "offset": 65536, "length": 178134946u64
        });
        assert_eq!(serde_json::to_value(&r).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<FilesStreamResult>(wire).unwrap(),
            r
        );
    }

    #[test]
    fn not_media_is_a_reason_code() {
        use crate::ApiErrorCode;
        assert_eq!(
            serde_json::to_value(ApiErrorCode::NotMedia).unwrap(),
            serde_json::json!("not_media")
        );
        assert_eq!(ApiErrorCode::from("not_media"), ApiErrorCode::NotMedia);
    }
}
