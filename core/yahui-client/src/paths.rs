//! Paths written in chat messages (docs/01-overview/01.04-files.md, "Paths
//! in messages"):
//!
//! - [`path_candidates`]: the one rule for what in a message may be a path,
//!   applied by the chat to an inline code span (liberal: its whole content
//!   is one path) or to a run of prose (strict: a path starts with `/`,
//!   `~/`, `./`, `../`, or has a `/` and a last component with an
//!   extension). Code blocks, explicit links, images and URLs never reach
//!   it: the chat's Markdown parser leaves them out.
//! - [`Client::check_paths`]: which candidates exist on the message's
//!   machine (`files.check`), through one cache per client: a found path is
//!   kept, a missing one is asked again on the next call (the message shown
//!   again), so a file that appears later becomes a link then.

use crate::client::Client;
use crate::files::FilesError;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::Mutex;
use yahui_protocol::files::{CheckedLink, FilesCheckResult, CHECK_LINKS_MAX, FILES_CHECK};
use yahui_protocol::{ConversationId, MachineId, TerminalId, WorkspaceId};

/// Longest candidate (bytes); longer text is not a path.
pub const PATH_MAX_BYTES: usize = 1024;
/// Found paths a client keeps (the oldest is dropped first).
pub const PATH_CACHE_MAX: usize = 4096;

/// A part of a text that may be a path: `start..end` in UTF-16 code units of
/// the text given, and the link as written there (with a `:line` or
/// `:line:col` suffix), which `files.check` and `files.resolve` take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathCandidate {
    pub start: usize,
    pub end: usize,
    pub link: String,
}

/// The candidates in `text`: an inline code span's whole content
/// (`code_span`), at most one; else the paths in a run of prose.
pub fn path_candidates(text: &str, code_span: bool) -> Vec<PathCandidate> {
    if code_span {
        return code_span_path(text)
            .map(|link| PathCandidate {
                start: 0,
                end: text.encode_utf16().count(),
                link,
            })
            .into_iter()
            .collect();
    }
    prose_paths(text)
}

/// Characters a path in prose is made of (ASCII only, so a path next to
/// Chinese text without a space ends where the text starts). `:` only in a
/// line suffix.
fn prose_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '/' | '+' | '@' | '%' | '=' | '-')
}

/// Characters before a run that make it part of something else: a URL or a
/// `host:path` (`:`), a variable (`$`), an escape (`\`).
fn joins_before(c: char) -> bool {
    matches!(c, ':' | '$' | '\\')
}

fn prose_paths(text: &str) -> Vec<PathCandidate> {
    let chars: Vec<char> = text.chars().collect();
    let mut units = Vec::with_capacity(chars.len() + 1);
    let mut u = 0;
    for c in &chars {
        units.push(u);
        u += c.len_utf16();
    }
    units.push(u);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !prose_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && prose_char(chars[i]) {
            i += 1;
        }
        let mut end = i;
        // A `:line` or `:line:col` suffix.
        for _ in 0..2 {
            let mut j = end;
            if j < chars.len() && chars[j] == ':' {
                j += 1;
                let digits = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j > digits {
                    end = j;
                    continue;
                }
            }
            break;
        }
        // A run that goes on after its suffix (`a.rs:12abc`), or with `:` and
        // more (`x:y`, `w1:t2:p3`), is something else; a full stop or a
        // colon that ends a sentence is not.
        let mut after = end;
        if end > i {
            while chars.get(after) == Some(&'.') {
                after += 1;
            }
        }
        let goes_on = match chars.get(after) {
            Some(&':') => chars.get(after + 1).is_some_and(|&c| prose_char(c)),
            Some(&c) => prose_char(c),
            None => false,
        };
        i = after;
        if goes_on || (start > 0 && joins_before(chars[start - 1])) {
            continue;
        }
        let mut path_end = end;
        let raw: String = chars[start..end].iter().collect();
        let (mut body, suffix) = split_suffix(&raw);
        // A full stop (or several) after a path ends the sentence.
        if suffix.is_empty() {
            let trimmed = body.trim_end_matches('.');
            path_end -= body.len() - trimmed.len();
            body = trimmed;
        }
        if body.len() + suffix.len() > PATH_MAX_BYTES || !prose_shape(body) {
            continue;
        }
        out.push(PathCandidate {
            start: units[start],
            end: units[path_end],
            link: format!("{body}{suffix}"),
        });
    }
    out
}

/// `path` and its `:line` / `:line:col` suffix.
fn split_suffix(s: &str) -> (&str, &str) {
    let mut cut = s.len();
    for _ in 0..2 {
        let head = &s[..cut];
        match head.rfind(':') {
            Some(k) if k + 1 < head.len() && head[k + 1..].bytes().all(|b| b.is_ascii_digit()) => {
                cut = k;
            }
            _ => break,
        }
    }
    (&s[..cut], &s[cut..])
}

/// The last component has an extension with a letter (`a.png`,
/// `archive.tar.gz`, `.env`), not a version (`v1.2`) or an abbreviation
/// (`e.g.`).
fn has_extension(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot + 1..];
    !ext.is_empty()
        && ext.len() <= 12
        && ext.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && ext.bytes().any(|b| b.is_ascii_alphabetic())
        && (dot > 0 || name.len() > 1)
}

/// What both rules refuse: a flag, a URL, an address with `@` before any
/// `/`, an empty component run (`a//b`), a folder written with its slash,
/// and no name at all.
fn refused(path: &str) -> bool {
    let first_slash = path.find('/').unwrap_or(path.len());
    path.is_empty()
        || path.starts_with('-')
        || path.contains("://")
        || path.contains("//")
        || path[..first_slash].contains('@')
        || path.ends_with('/')
        || matches!(path, "." | ".." | "~")
}

/// Prose: starts with `/`, `~/`, `./` or `../`, or has a `/`; either way
/// the rest has another `/` or the last component an extension.
fn prose_shape(path: &str) -> bool {
    if refused(path) {
        return false;
    }
    let rest = ["../", "./", "~/", "/"]
        .iter()
        .find_map(|p| path.strip_prefix(p));
    match rest {
        Some(rest) => !rest.is_empty() && (rest.contains('/') || has_extension(rest)),
        None => path.contains('/') && has_extension(path),
    }
}

/// An inline code span whose whole content is one path: one token (spaces
/// only inside `<…>`, as an explicit link's target allows), with a `/` or
/// an extension. Any non-ASCII letter may be part of it.
fn code_span_path(text: &str) -> Option<String> {
    let inner = match text.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
        Some(t) if !t.contains(['\n', '\t']) => t,
        _ => {
            if text.chars().any(char::is_whitespace) {
                return None;
            }
            text
        }
    };
    if inner.len() > PATH_MAX_BYTES
        || inner.trim() != inner
        || inner.contains(|c: char| "()[]{}<>|;'\"`$*?!,".contains(c))
    {
        return None;
    }
    let (body, _) = split_suffix(inner);
    if refused(body) || body.contains(':') {
        return None;
    }
    let rest = ["../", "./", "~/", "/"]
        .iter()
        .find_map(|p| body.strip_prefix(p))
        .unwrap_or(body);
    (!rest.is_empty() && (body.contains('/') || has_extension(body))).then(|| inner.to_owned())
}

/// The message a path was written in: its machine, and what a relative path
/// resolves against there (its terminal's or conversation's folder, else its
/// workspace's).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PathContext {
    pub machine: MachineId,
    pub workspace: Option<WorkspaceId>,
    pub terminal: Option<TerminalId>,
    pub conversation: Option<ConversationId>,
}

/// The paths found so far, per context and link.
#[derive(Default)]
pub(crate) struct PathCache {
    found: HashMap<(PathContext, String), CheckedLink>,
    order: VecDeque<(PathContext, String)>,
}

impl Client {
    /// The links among `links` that exist on the context's machine and that
    /// this device may open, with their kind and size, in the order given:
    /// the found ones kept from before, the others asked with `files.check`
    /// (at most [`CHECK_LINKS_MAX`] per request). A link not found, and
    /// every link of a request that fails (no route, a source without
    /// `files.check`), is not answered and not kept.
    pub async fn check_paths(&self, ctx: &PathContext, links: &[String]) -> Vec<CheckedLink> {
        check_cached(&self.inner.path_cache, ctx, links, |chunk| async move {
            let r: FilesCheckResult = self
                .files_call(
                    &ctx.machine,
                    FILES_CHECK,
                    json!({"machine_id": ctx.machine, "links": chunk, "workspace_id": ctx.workspace,
                           "terminal_id": ctx.terminal, "conversation_id": ctx.conversation}),
                )
                .await?;
            Ok(r.found)
        })
        .await
    }
}

pub(crate) async fn check_cached<F, Fut>(
    cache: &Mutex<PathCache>,
    ctx: &PathContext,
    links: &[String],
    ask: F,
) -> Vec<CheckedLink>
where
    F: Fn(Vec<String>) -> Fut,
    Fut: Future<Output = Result<Vec<CheckedLink>, FilesError>>,
{
    let mut seen = HashSet::new();
    let wanted: Vec<&String> = links.iter().filter(|l| seen.insert(l.as_str())).collect();
    let unknown: Vec<String> = {
        let c = cache.lock().unwrap();
        wanted
            .iter()
            .filter(|l| !c.found.contains_key(&(ctx.clone(), l.to_string())))
            .map(|l| l.to_string())
            .collect()
    };
    for chunk in unknown.chunks(CHECK_LINKS_MAX) {
        let Ok(found) = ask(chunk.to_vec()).await else {
            continue;
        };
        let mut c = cache.lock().unwrap();
        for f in found {
            if !chunk.contains(&f.link) {
                continue;
            }
            let key = (ctx.clone(), f.link.clone());
            if c.found.insert(key.clone(), f).is_none() {
                c.order.push_back(key);
            }
        }
        while c.order.len() > PATH_CACHE_MAX {
            if let Some(old) = c.order.pop_front() {
                c.found.remove(&old);
            }
        }
    }
    let c = cache.lock().unwrap();
    wanted
        .iter()
        .filter_map(|l| c.found.get(&(ctx.clone(), l.to_string())).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use yahui_protocol::files::LinkKind;

    fn links(text: &str, code: bool) -> Vec<String> {
        path_candidates(text, code).into_iter().map(|c| c.link).collect()
    }

    /// The candidate rule, prose and code spans, with its false friends.
    #[test]
    fn candidate_table() {
        let prose: &[(&str, &[&str])] = &[
            ("see /tmp/demo.mp4 for it", &["/tmp/demo.mp4"]),
            ("open ~/notes/a.md now", &["~/notes/a.md"]),
            ("run ./scripts/build.sh", &["./scripts/build.sh"]),
            ("up in ../shared/x.txt", &["../shared/x.txt"]),
            ("edit src/lib.rs:12 and src/main.rs:3:7", &["src/lib.rs:12", "src/main.rs:3:7"]),
            ("the folder /var/log/system and more", &["/var/log/system"]),
            ("a file at the root /hosts.txt", &["/hosts.txt"]),
            // Ends of sentences and brackets.
            ("It is in out/a.png.", &["out/a.png"]),
            ("See src/a.rs:12. Then", &["src/a.rs:12"]),
            ("look at out/a.png: it shows", &["out/a.png"]),
            ("first out/a.png, then out/b.png", &["out/a.png", "out/b.png"]),
            ("(see out/a.png)", &["out/a.png"]),
            ("[out/a.png]", &["out/a.png"]),
            ("\"out/a.png\"", &["out/a.png"]),
            // Chinese prose with no space around the path.
            ("文件在/tmp/a.png里", &["/tmp/a.png"]),
            ("截图保存为out/shot.png，请查看", &["out/shot.png"]),
            // False friends.
            ("and/or", &[]),
            ("a ratio of 3/4 or a/b", &[]),
            ("version v1.2 and 2.1.357", &[]),
            ("call foo.bar() first", &[]),
            ("pass --flag or -x", &[]),
            ("ssh user@host and user@host:/tmp/a.png", &[]),
            ("pane w11:tF:p2T and machine-a:w1:t2:p3", &[]),
            ("e.g. this, i.e. that", &[]),
            ("a URL https://example.com/a.png", &[]),
            ("a command /help or /", &[]),
            ("$HOME/x.txt and C:\\x\\y.txt", &[]),
            ("a folder src/ and a//b.txt", &[]),
            ("src/main without an extension", &[]),
            ("odd src/a.rs:12abc", &[]),
        ];
        for (text, want) in prose {
            assert_eq!(links(text, false), *want, "prose: {text:?}");
        }
        let code: &[(&str, Option<&str>)] = &[
            ("out/demo.mp4", Some("out/demo.mp4")),
            ("/tmp/x", Some("/tmp/x")),
            ("src/main", Some("src/main")),
            ("README.md", Some("README.md")),
            ("~/截图/图.png", Some("~/截图/图.png")),
            ("src/lib.rs:12:3", Some("src/lib.rs:12:3")),
            ("<out/my shot.png>", Some("out/my shot.png")),
            (".env", Some(".env")),
            // False friends.
            ("out/my shot.png", None),
            ("v1.2", None),
            ("2.1.357", None),
            ("foo.bar()", None),
            ("--flag", None),
            ("user@host", None),
            ("w11:tF:p2T", None),
            ("e.g.", None),
            ("https://example.com/a.png", None),
            ("$HOME/a.txt", None),
            ("src/", None),
            ("ls -la", None),
            ("~", None),
            ("/", None),
            ("make", None),
        ];
        for (text, want) in code {
            assert_eq!(
                links(text, true),
                want.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "code: {text:?}"
            );
        }
    }

    /// Offsets are UTF-16 units of the text given, around the path only.
    #[test]
    fn candidate_offsets_are_utf16() {
        let c = path_candidates("图 out/a.png.", false);
        assert_eq!(
            c,
            [PathCandidate {
                start: 2,
                end: 11,
                link: "out/a.png".into()
            }]
        );
        let c = path_candidates("😀/tmp/a.png", false);
        assert_eq!((c[0].start, c[0].end), (2, 12));
        let c = path_candidates("图/a.png", true);
        assert_eq!((c[0].start, c[0].end, c[0].link.as_str()), (0, 7, "图/a.png"));
    }

    fn ctx() -> PathContext {
        PathContext {
            machine: "machine-a".into(),
            workspace: Some("w1".into()),
            terminal: None,
            conversation: Some("c1".into()),
        }
    }

    fn found(link: &str) -> CheckedLink {
        CheckedLink {
            link: link.into(),
            kind: LinkKind::Image,
            size: 1,
        }
    }

    /// A found path is asked once; a missing one again on every call, until
    /// it is there; a failed request keeps nothing.
    #[tokio::test]
    async fn cache_keeps_found_and_asks_missing_again() {
        let cache = Mutex::new(PathCache::default());
        let exists = Mutex::new(HashSet::from(["a.png".to_string(), "c.mp4".to_string()]));
        let asked = Mutex::new(Vec::<Vec<String>>::new());
        let fail = AtomicUsize::new(0);
        let ask = |chunk: Vec<String>| {
            asked.lock().unwrap().push(chunk.clone());
            let ex = exists.lock().unwrap().clone();
            let failing = fail.load(Ordering::SeqCst) > 0;
            async move {
                if failing {
                    return Err(FilesError::Protocol("down".into()));
                }
                Ok(chunk.iter().filter(|l| ex.contains(l.as_str())).map(|l| found(l)).collect::<Vec<_>>())
            }
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let names = |v: Vec<CheckedLink>| v.into_iter().map(|f| f.link).collect::<Vec<_>>();
        let got = check_cached(&cache, &ctx(), &s(&["a.png", "b.png", "c.mp4", "a.png"]), ask).await;
        assert_eq!(names(got), ["a.png", "c.mp4"]);
        assert_eq!(*asked.lock().unwrap(), [s(&["a.png", "b.png", "c.mp4"])]);
        // Shown again: only the missing one is asked.
        let got = check_cached(&cache, &ctx(), &s(&["a.png", "b.png"]), ask).await;
        assert_eq!(names(got), ["a.png"]);
        assert_eq!(asked.lock().unwrap().last().unwrap(), &s(&["b.png"]));
        // It appears: the next showing links it, and then it is kept.
        exists.lock().unwrap().insert("b.png".into());
        let got = check_cached(&cache, &ctx(), &s(&["a.png", "b.png"]), ask).await;
        assert_eq!(names(got), ["a.png", "b.png"]);
        let n = asked.lock().unwrap().len();
        let got = check_cached(&cache, &ctx(), &s(&["b.png", "a.png"]), ask).await;
        assert_eq!(names(got), ["b.png", "a.png"]);
        assert_eq!(asked.lock().unwrap().len(), n, "nothing asked");
        // Another context asks for itself.
        let other = PathContext {
            workspace: Some("w2".into()),
            ..ctx()
        };
        check_cached(&cache, &other, &s(&["a.png"]), ask).await;
        assert_eq!(asked.lock().unwrap().len(), n + 1);
        // A failing request: the known ones only, nothing kept.
        fail.store(1, Ordering::SeqCst);
        let got = check_cached(&cache, &ctx(), &s(&["a.png", "d.png"]), ask).await;
        assert_eq!(names(got), ["a.png"]);
        fail.store(0, Ordering::SeqCst);
        // More links than one request takes: several requests.
        asked.lock().unwrap().clear();
        let many: Vec<String> = (0..CHECK_LINKS_MAX + 6).map(|i| format!("m{i}.png")).collect();
        check_cached(&cache, &ctx(), &many, ask).await;
        let sizes: Vec<usize> = asked.lock().unwrap().iter().map(Vec::len).collect();
        assert_eq!(sizes, [CHECK_LINKS_MAX, 6]);
    }
}
