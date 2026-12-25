//! pi and oh-my-pi session files (`~/.pi/agent/sessions/--<cwd>--/<ts>_<id>.jsonl`,
//! `~/.omp/agent/sessions/<cwd>/<ts>_<id>.jsonl`): one header, then entries
//! linked into a tree by `id`/`parentId`. Facts from pi's and omp's source
//! and docs; shapes not marked observed are checked against fixtures only.
//!
//! Only the current branch is projected (03.03 §11, answer 5). The leaf is the
//! last entry (omp: unless it names an `activeLeafId`); a pre-scan of the
//! file finds it, entries off the path are hidden (`off_branch`). An append
//! whose parent is not the current leaf moves the branch: the conversation
//! is re-read under a new generation (`branch_changed`).

use crate::content::{first_line, Render};
use crate::follower::{Child, Format, Outcome};
use crate::projection::{Projection, Rec};
use crate::tools;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use yahui_protocol::agent::*;

pub const KIND: &str = "pi";
pub const OMP_KIND: &str = "omp";

/// Messages omp marks as aborts that are not errors.
const ABORT_SENTINELS: &[&str] = &["Interrupted by user", "Request was aborted", "__omp.silent_abort__"];

/// The title a record of type `t` sets: the header's (`session`) and
/// omp's title slot (`title`) when they carry one, a rename
/// (`session_info`, `title_change`) always; `None` for any other record,
/// and a header or slot without one. The reader and the bounded read
/// ([`title_of`]) both go by it.
fn title_record(t: &str, v: &Value) -> Option<Option<String>> {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_owned);
    match t {
        "session" => s("/title").map(Some),
        "title" => s("/title").filter(|t| !t.is_empty()).map(Some),
        "session_info" | "title_change" => Some(s("/name").or_else(|| s("/title"))),
        _ => None,
    }
}

/// The session's title from its file's first two records (the header, and
/// omp's title slot, which omp rewrites in place) and its last
/// [`TITLE_TAIL`](crate::agents::TITLE_TAIL) bytes, in file order: the
/// last title record's ([`AgentDef::title`](crate::agents::AgentDef::title));
/// `None` when they hold none.
pub fn title_of(path: &Path, _session: &str) -> Option<Option<String>> {
    let needles: [&[u8]; 3] = [b"\"title\"", b"\"session_info\"", b"\"title_change\""];
    let head = crate::agents::head_records(path, 2)?;
    let tail = crate::agents::tail_records(path, crate::agents::TITLE_TAIL, &needles)?;
    head.iter().chain(tail.iter()).filter_map(|v| title_record(v.get("type")?.as_str()?, v)).last()
}

/// omp's terminal title without its mark
/// ([`AgentDef::terminal_title`](crate::agents::AgentDef::terminal_title)):
/// omp writes `π <mark> <title>`, the mark `>` at rest and a spinner frame
/// while it works, the title its session's, else its folder's name
/// (observed on omp 19.8.12). `None`: a title not in that form.
pub fn omp_terminal_title(s: &str) -> Option<String> {
    let (mark, title) = s.trim().strip_prefix("π ")?.split_once(' ')?;
    let title = title.trim();
    (mark.chars().count() == 1 && !title.is_empty()).then(|| title.to_owned())
}

pub fn factory(path: &Path) -> Box<dyn Format> {
    Box::new(Pi::new(path))
}

pub struct Pi {
    dir: PathBuf,
    /// Entry ids on the current branch (from the pre-scan); `None`: keep all.
    path: Option<HashSet<String>>,
    /// Entry ids that existed at the pre-scan.
    scanned: HashSet<String>,
    leaf: Option<String>,
    branch_moved: bool,
    last_user: Option<ItemId>,
    tools: HashMap<String, String>,
    children: BTreeMap<String, Child>,
    /// The agent's directory (`<agent>/sessions/…/<file>.jsonl`): its custom
    /// model file gives the window (`window::pi_like`).
    agent_dir: Option<PathBuf>,
    /// The model the window was last looked up for.
    window_of: Option<String>,
    /// omp's side-question files read so far.
    side: SideFiles,
    /// Side questions whose file is not read whole yet: missing, or not
    /// `complete`; looked for again after every read.
    asides: Vec<OpenAside>,
    /// Side files a side question took (two asked at the same entry).
    side_taken: HashSet<String>,
}

/// omp's side questions (observed, 19.8.12): a `model_usage` line with
/// `purpose: "btw"` holds only the answer (`completion.reply`); the question
/// is in a file beside the session, `<session>/btw-history/entry-<id>.json`
/// (`question`, `answer`, `status`, `createdAt` in ms, `id`, `leafId`: the
/// entry the line continues, its `parentId`).
#[derive(Default)]
struct SideFiles {
    /// The folder's modification time when it was last listed.
    listed: Option<SystemTime>,
    /// Each file read: its modification time then, and what it holds
    /// (`None`: unreadable).
    files: HashMap<PathBuf, (Option<SystemTime>, Option<SideEntry>)>,
}

#[derive(Clone)]
struct SideEntry {
    id: String,
    leaf: Option<String>,
    question: Option<String>,
    answer: Option<String>,
    status: Option<String>,
    created_ms: Option<i64>,
}

struct OpenAside {
    item: ItemId,
    leaf: Option<String>,
    reply: Option<String>,
    /// Its side file, once found.
    file: Option<PathBuf>,
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl SideFiles {
    /// Lists `dir` again when it changed and reads the files that changed,
    /// and `also` (files already found that are not complete) when they did.
    fn refresh(&mut self, dir: &Path, also: &[PathBuf]) {
        let now = modified(dir);
        if now.is_some() && now != self.listed {
            self.listed = now;
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("entry-") && name.ends_with(".json") {
                    self.read(e.path());
                }
            }
        }
        for p in also {
            self.read(p.clone());
        }
    }

    fn read(&mut self, p: PathBuf) {
        let m = modified(&p);
        if self.files.get(&p).is_some_and(|(t, _)| *t == m) {
            return;
        }
        let entry = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| {
            let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
            Some(SideEntry { id: s("id")?, leaf: s("leafId"), question: s("question"), answer: s("answer"), status: s("status"), created_ms: v.get("createdAt").and_then(Value::as_i64) })
        });
        self.files.insert(p, (m, entry));
    }

    /// The file of the question asked at entry `leaf` that no other question
    /// took: the one whose answer is `reply` first, then the earliest asked.
    fn find(&self, leaf: Option<&str>, reply: Option<&str>, taken: &HashSet<String>) -> Option<PathBuf> {
        let mut c: Vec<(&PathBuf, &SideEntry)> = self
            .files
            .iter()
            .filter_map(|(p, (_, e))| e.as_ref().map(|e| (p, e)))
            .filter(|(_, e)| leaf.is_some() && e.leaf.as_deref() == leaf && !taken.contains(&e.id))
            .collect();
        c.sort_by_key(|(p, e)| (reply.is_none() || e.answer.as_deref() != reply, e.created_ms, (*p).clone()));
        c.first().map(|(p, _)| (*p).clone())
    }
}

/// Reads `(id, parentId, activeLeafId)` of every entry and returns the
/// entries on the branch that ends at the leaf.
fn current_branch(path: &Path) -> Option<(HashSet<String>, HashSet<String>, Option<String>)> {
    let f = std::fs::File::open(path).ok()?;
    let mut parents: HashMap<String, Option<String>> = HashMap::new();
    let mut leaf: Option<String> = None;
    for line in std::io::BufReader::new(f).split(b'\n').map_while(Result::ok) {
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        let Some(id) = v.get("id").and_then(Value::as_str) else { continue };
        if v.get("type").and_then(Value::as_str) == Some("session") {
            continue;
        }
        let parent = v.get("parentId").and_then(Value::as_str).map(str::to_owned);
        parents.insert(id.to_owned(), parent);
        leaf = match v.get("activeLeafId") {
            Some(Value::String(a)) => Some(a.clone()),
            Some(Value::Null) => None,
            _ => Some(id.to_owned()),
        };
    }
    let mut on = HashSet::new();
    let all: HashSet<String> = parents.keys().cloned().collect();
    let mut cur = leaf.clone();
    while let Some(id) = cur {
        if !on.insert(id.clone()) {
            break;
        }
        cur = parents.get(&id).cloned().flatten();
    }
    Some((on, all, leaf))
}

fn tool_item(id: &str) -> ItemId {
    ItemId::from(format!("t:{id}"))
}

/// Adds the counters of a `usage` object (`input`, `output`, `cacheRead`,
/// `cacheWrite`, `reasoning`, `totalTokens`, `cost.total`) to `acc`.
fn add_usage(acc: &mut Usage, u: &serde_json::Map<String, Value>) {
    let sum = |slot: &mut Option<u64>, k: &str| {
        if let Some(v) = u.get(k).and_then(Value::as_u64) {
            *slot = Some(slot.unwrap_or(0) + v);
        }
    };
    sum(&mut acc.input_tokens, "input");
    sum(&mut acc.output_tokens, "output");
    sum(&mut acc.cache_read_tokens, "cacheRead");
    sum(&mut acc.cache_write_tokens, "cacheWrite");
    sum(&mut acc.reasoning_tokens, "reasoning");
    sum(&mut acc.total_tokens, "totalTokens");
    if let Some(c) = u.get("cost").and_then(|c| c.get("total")).and_then(Value::as_f64) {
        let prev = acc.cost.as_ref().map(|c| c.amount).unwrap_or(0.0);
        acc.cost = Some(Cost { amount: prev + c, currency: "USD".into() });
    }
}

fn tool_meta(name: &str, args: &Value) -> (ToolKind, Option<ToolDisplay>, Option<String>) {
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_owned);
    let n = |k: &str| args.get(k).and_then(Value::as_u64).map(|v| v as u32);
    match name {
        "read" => {
            let path = s("path").unwrap_or_default();
            let start = n("offset");
            let end = match (start, n("limit")) {
                (Some(a), Some(l)) if l > 0 => Some(a + l - 1),
                _ => None,
            };
            (
                ToolKind::Read,
                Some(ToolDisplay::Read { path: path.clone(), start_line: start, end_line: end, total_lines: None, media: None, entries: None }),
                Some(path),
            )
        }
        "ls" => {
            let path = s("path").unwrap_or_else(|| ".".into());
            (
                ToolKind::Read,
                Some(ToolDisplay::Read { path: path.clone(), start_line: None, end_line: None, total_lines: None, media: Some(ReadMedia::Directory), entries: None }),
                Some(path),
            )
        }
        "bash" | "powershell" => {
            let command = s("command").unwrap_or_default();
            (
                ToolKind::Execute,
                Some(ToolDisplay::Shell { command: command.clone(), cwd: None, description: None, exit_code: None, task_id: None }),
                first_line(&command),
            )
        }
        "edit" | "write" | "ast_edit" => (ToolKind::Edit, None, s("path")),
        "grep" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Content, pattern: s("pattern"), root: s("path"), matches: None, files: None, truncated: None, hits: None }),
            s("pattern"),
        ),
        "find" | "glob" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Files, pattern: s("pattern"), root: s("path"), matches: None, files: None, truncated: None, hits: None }),
            s("pattern"),
        ),
        "web_search" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web { op: WebOp::Search, url: None, query: s("query"), status_code: None, bytes: None, results: vec![] }),
            s("query"),
        ),
        "todo" => (ToolKind::Plan, None, s("op")),
        "task" => (ToolKind::Agent, None, None),
        "ask" => (ToolKind::Other, None, s("question")),
        // omp 18.x plan mode: the plan is submitted for review by `propose`
        // (its body is the plan file, not in the record).
        "propose" => (ToolKind::Plan, None, s("title")),
        _ => match tools::mcp_display(name) {
            Some(d) => (ToolKind::Mcp, Some(d), None),
            None => (ToolKind::Other, None, None),
        },
    }
}

impl Pi {
    pub fn new(path: &Path) -> Self {
        let scan = current_branch(path);
        Pi {
            dir: path.with_extension(""),
            leaf: None,
            scanned: scan.as_ref().map(|s| s.1.clone()).unwrap_or_default(),
            path: Some(scan.map(|s| s.0).unwrap_or_default()),
            branch_moved: false,
            last_user: None,
            tools: HashMap::new(),
            children: BTreeMap::new(),
            agent_dir: crate::window::above(path, "sessions"),
            window_of: None,
            side: SideFiles::default(),
            asides: Vec::new(),
            side_taken: HashSet::new(),
        }
    }

    /// A side question (`model_usage` with `purpose: "btw"`): an item in no
    /// turn where the line is, the answer from the line, the question from
    /// its side file when there is one (else none; never an error).
    fn side_question(&mut self, p: &mut Projection, rec: &Rec, id: &str) {
        let answer = p.body(rec, "/completion/reply", Render::Text);
        // The line is written once the answer is: `stop` as observed.
        let state = match rec.str("/stopReason") {
            Some("stop") => SideQuestionState::Completed,
            Some("error") => SideQuestionState::Failed,
            _ => SideQuestionState::Indeterminate,
        };
        let item = ItemId::from(format!("btw:{id}"));
        p.upsert_outside_turn(item.clone(), rec.pos(), rec.str("/timestamp"), ItemBody::SideQuestion(SideQuestion { state, question: None, answer, asked_at: None }));
        self.asides.push(OpenAside { item, leaf: rec.str("/parentId").map(str::to_owned), reply: rec.str("/completion/reply").map(str::to_owned), file: None });
        self.complete_asides(p);
    }

    /// Fills the open side questions from their side files as they are now:
    /// the question, when it was asked, and the file's `status` (`complete`
    /// as observed; another word: `unknown`). One stays open until its file
    /// says `complete`, so a file written or rewritten after its line
    /// completes it.
    fn complete_asides(&mut self, p: &mut Projection) {
        if self.asides.is_empty() {
            return;
        }
        let also: Vec<PathBuf> = self.asides.iter().filter_map(|a| a.file.clone()).collect();
        self.side.refresh(&self.dir.join("btw-history"), &also);
        let (side, taken) = (&self.side, &mut self.side_taken);
        self.asides.retain_mut(|a| {
            if a.file.is_none() {
                a.file = side.find(a.leaf.as_deref(), a.reply.as_deref(), taken);
            }
            let Some(e) = a.file.as_ref().and_then(|f| side.files.get(f)).and_then(|(_, e)| e.as_ref()) else { return true };
            taken.insert(e.id.clone());
            let text = |s: &Option<String>| s.as_deref().filter(|t| !t.trim().is_empty()).map(crate::content::bounded);
            let complete = e.status.as_deref() == Some("complete");
            p.update(&a.item, |b| {
                if let ItemBody::SideQuestion(q) = b {
                    q.question = text(&e.question);
                    q.asked_at = e.created_ms.map(crate::agents::rfc3339_from_unix_ms);
                    if q.answer.is_none() {
                        q.answer = text(&e.answer);
                    }
                    if e.status.is_some() {
                        q.state = if complete { SideQuestionState::Completed } else { SideQuestionState::Indeterminate };
                    }
                }
            });
            !complete
        });
    }

    fn setting(p: &mut Projection, rec: &Rec, category: SettingCategory, value: &str, by: Option<ChangedBy>) {
        let ts = rec.str("/timestamp");
        let prev = p.info().setting(&category).map(|s| s.value.clone());
        if prev.as_deref() == Some(value) {
            return;
        }
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting { category: category.clone(), value: value.to_owned(), label: None, observed_at: ts.map(str::to_owned) });
        });
        if prev.is_some() || by.is_some() {
            p.upsert(
                format!("cfg{}:{}", rec.offset, category.as_str()),
                rec.pos(),
                ts,
                ItemBody::ConfigChange(ConfigChange { category, value: value.to_owned(), previous: prev, by, reason: None }),
            );
        }
    }

    fn blocks(p: &mut Projection, rec: &Rec, ptr: &str) -> Vec<Block> {
        match rec.get(ptr) {
            Value::String(_) => p.body(rec, ptr, Render::Text).map(|body| vec![Block::Text { body }]).unwrap_or_default(),
            Value::Array(arr) => {
                let mut out = Vec::new();
                for (i, b) in arr.iter().enumerate() {
                    let bp = format!("{ptr}/{i}");
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(body) = p.body(rec, &format!("{bp}/text"), Render::Text) {
                                out.push(Block::Text { body });
                            }
                        }
                        Some("image") => out.push(Block::Image(Self::image(p, rec, &bp, b))),
                        _ => {}
                    }
                }
                out
            }
            _ => vec![],
        }
    }

    /// An image content block (`{type: "image", data, mimeType}`) by
    /// reference. omp externalizes images to its blob store
    /// (`data: "blob:sha256:<hash>"`), which is not read: no content.
    fn image(p: &mut Projection, rec: &Rec, bp: &str, b: &Value) -> MediaBlock {
        let mime = b.get("mimeType").and_then(Value::as_str);
        let data = b.get("data").and_then(Value::as_str).unwrap_or("");
        if data.starts_with("blob:") {
            return MediaBlock { content: None, mime: mime.map(str::to_owned), name: None, width: None, height: None, path: None, size: None, attachment_id: None };
        }
        p.image(rec, &format!("{bp}/data"), mime)
    }

    /// The image blocks of a tool result's content, in order.
    fn result_images(p: &mut Projection, rec: &Rec, ptr: &str) -> Vec<MediaBlock> {
        let mut out = Vec::new();
        for (i, b) in rec.get(ptr).as_array().into_iter().flatten().enumerate() {
            if b.get("type").and_then(Value::as_str) == Some("image") {
                out.push(Self::image(p, rec, &format!("{ptr}/{i}"), b));
            }
        }
        out
    }

    fn user(&mut self, p: &mut Projection, rec: &Rec, id: &str) -> Outcome {
        let ts = rec.str("/timestamp");
        if rec.get("/message/synthetic").as_bool() == Some(true) {
            return Outcome::Hidden("model_context");
        }
        if rec.get("/message/parentIrc").is_object() {
            let body = p.body(rec, "/message/parentIrc/body", Render::Text);
            p.upsert(
                format!("p:{id}"),
                rec.pos(),
                ts,
                ItemBody::PeerMessage(PeerMessage { state: PeerState::Delivered, from: rec.str("/message/parentIrc/from").map(str::to_owned), from_session: None, body, to: None, message_type: None, encrypted: None, task_id: None }),
            );
            return Outcome::Mapped;
        }
        let blocks = Self::blocks(p, rec, "/message/content");
        let item = ItemId::from(format!("u:{id}"));
        let pos = rec.pos();
        // A prompt recorded while the turn still runs (its last response
        // asked for tools: stopReason toolUse) was steered into it: pi 1.6
        // shows it as "Steering:" and writes it when it is delivered, with no
        // flag of its own (observed).
        let running = p.current_turn().is_some_and(|t| t.state == TurnState::Running && t.origin.as_ref().and_then(|o| o.item_id.as_ref()).is_some());
        let delivery = if rec.get("/message/steering").as_bool() == Some(true) || running { Some(Delivery::Steer) } else { None };
        if delivery.is_none() {
            p.begin_turn(format!("turn:{id}"), pos, ts, TurnOriginKind::Prompt, Some(item.as_str()));
        }
        p.upsert(item.clone(), pos, ts, ItemBody::UserMessage(UserMessage { blocks, delivery, command_id: None }));
        self.last_user = Some(item);
        Outcome::Mapped
    }

    fn assistant(&mut self, p: &mut Projection, rec: &Rec, id: &str) -> Outcome {
        let ts = rec.str("/timestamp");
        let model = rec.str("/message/model").map(str::to_owned);
        p.ensure_turn(format!("turn:{id}"), rec.offset * 256, ts);
        let stop = rec.str("/message/stopReason");
        let err = rec.str("/message/errorMessage");
        let aborted = stop == Some("aborted") || err.is_some_and(|e| ABORT_SENTINELS.contains(&e));
        // The answer's text and images, in the order written.
        let mut texts = Vec::new();
        let blocks = rec.get("/message/content").as_array().cloned().unwrap_or_default();
        for (i, b) in blocks.iter().enumerate() {
            let bp = format!("/message/content/{i}");
            match b.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    if let Some(body) = p.body(rec, &format!("{bp}/text"), Render::Text) {
                        texts.push(Block::Text { body });
                    }
                }
                "thinking" | "redactedThinking" => {
                    let body = if b.get("redacted").and_then(Value::as_bool) == Some(true) { None } else { p.body(rec, &format!("{bp}/thinking"), Render::Text) };
                    let visibility = if body.is_some() { ReasoningVisibility::Full } else { ReasoningVisibility::Redacted };
                    p.upsert(format!("r:{id}:{i}"), rec.pos(), ts, ItemBody::Reasoning(Reasoning { visibility, body, subject: None, duration_ms: None, tokens: None, streaming: None }));
                }
                "toolCall" => {
                    let Some(call) = b.get("id").and_then(Value::as_str) else { continue };
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("unknown");
                    let args = b.get("arguments").cloned().unwrap_or(Value::Null);
                    let (kind, mut display, summary) = tool_meta(name, &args);
                    if name == "task" {
                        display = Some(ToolDisplay::Task {
                            task_id: TaskId::from(call),
                            agent_type: args.get("agent").and_then(Value::as_str).map(str::to_owned),
                            description: args.get("task").and_then(Value::as_str).and_then(first_line),
                            background: None,
                        });
                        let item = tool_item(call);
                        p.set_facts(|f| {
                            f.tasks.insert(call.to_owned(), Task {
                                id: TaskId::from(call), kind: TaskKind::Subagent, state: TaskState::Running, title: args.get("task").and_then(Value::as_str).and_then(first_line),
                                agent: None, model: None, launched_by: Some(item), parent_task_id: None, child_conversation: None, background: None,
                                started_at: ts.map(str::to_owned), ended_at: None, duration_ms: None, progress: None, summary: None, output: None, last_event: None,
                            });
                        });
                    }
                    let input = p.body(rec, &format!("{bp}/arguments"), Render::Json);
                    self.tools.insert(call.to_owned(), name.to_owned());
                    p.upsert(
                        tool_item(call),
                        rec.pos(),
                        ts,
                        ItemBody::ToolCall(Box::new(ToolCall {
                            call_id: call.to_owned(), name: name.to_owned(), kind, state: ToolState::Running, title: None, summary, decision: None,
                            input, output: None, images: vec![], error: None, output_cleared: None, display, locations: vec![], duration_ms: None, requester: None,
                            started_at: ts.map(str::to_owned), ended_at: None,
                        })),
                    );
                }
                // omp appends the images a provider generates natively
                // (Responses image generation) as `{type: "image", data,
                // mimeType}`. Inline base64 is shown by reference; an image
                // in omp's blob store (`blob:sha256:…`) is not read and stays
                // unsupported.
                "image" if !b.get("data").and_then(Value::as_str).is_some_and(|d| d.starts_with("blob:")) => {
                    texts.push(Block::Image(Self::image(p, rec, &bp, b)));
                }
                "fallback" => {
                    if let Some(to) = b.pointer("/to/model").and_then(Value::as_str) {
                        Self::setting(p, rec, SettingCategory::Model, to, Some(ChangedBy::Fallback));
                    }
                }
                other => p.unsupported(rec, format!("assistant:{other}"), b.get("data").is_some()),
            }
        }
        let ending = match stop {
            Some("length") => Some(MessageEnding::MaxTokens),
            Some("aborted") => Some(MessageEnding::Stopped),
            _ => None,
        };
        if !texts.is_empty() {
            p.upsert(
                format!("m:{id}"),
                rec.pos(),
                ts,
                ItemBody::AssistantMessage(AssistantMessage {
                    blocks: texts,
                    phase: Some(if stop == Some("toolUse") { MessagePhase::Commentary } else { MessagePhase::Answer }),
                    model: model.clone(),
                    ending,
                    streaming: None,
                    author: None,
                    final_answer: (stop == Some("stop")).then_some(true),
                }),
            );
        }
        // The selected model is what `model_change` says (written when the
        // session starts and on every switch). The model a response ran on
        // is spelled apart (`provider`, `model`) and may differ from it (a
        // virtual model's physical one): it only fills the setting while no
        // model is known, spelled as `model_change` spells it.
        let known = p.info().setting(&SettingCategory::Model).is_some();
        if let (Some(m), false) = (&model, known) {
            let value = match rec.str("/message/provider") {
                Some(pr) => format!("{pr}/{m}"),
                None => m.clone(),
            };
            Self::setting(p, rec, SettingCategory::Model, &value, None);
        }
        // Usage: the response's own counters, added to the turn's and the
        // session's totals (pi keeps no session total of its own).
        if let Some(u) = rec.get("/message/usage").as_object() {
            let g = |k: &str| u.get(k).and_then(Value::as_u64);
            p.with_turn(|t| add_usage(t.usage.get_or_insert_with(Usage::default), u));
            p.set_info(|i| add_usage(i.usage.get_or_insert_with(Usage::default), u));
            if let Some(input) = g("input") {
                let used = input + g("cacheRead").unwrap_or(0) + g("cacheWrite").unwrap_or(0);
                p.set_info(|i| i.context.get_or_insert_with(ContextUsage::default).used_tokens = Some(used));
            }
        }
        match stop {
            Some("toolUse") | Some("pending") | None => {}
            Some(s) => {
                let (outcome, error) = if aborted {
                    (TurnOutcome::Interrupted, None)
                } else {
                    match s {
                        "stop" => (TurnOutcome::Completed, None),
                        "length" => (TurnOutcome::Truncated, None),
                        "error" => (
                            TurnOutcome::Failed,
                            Some(TurnError { category: ErrorCategory::Indeterminate, code: rec.str("/message/errorStatus").map(str::to_owned), message: err.map(crate::content::bounded), retryable: None, resets_at: None }),
                        ),
                        "deferred" => (TurnOutcome::from("deferred"), None),
                        other => (TurnOutcome::from(other), None),
                    }
                };
                if aborted {
                    let ids: Vec<ItemId> = p.current_turn_id().map(|t| p.turn_item_ids(t).to_vec()).unwrap_or_default();
                    for i in ids {
                        p.tool(&i, |tc| {
                            if !tc.state.is_final() {
                                tc.state = ToolState::Interrupted;
                            }
                        });
                    }
                }
                let dur = rec.u64("/message/durationMs").or_else(|| rec.u64("/message/duration"));
                p.with_turn(|t| {
                    t.state = TurnState::Ended;
                    t.outcome = Some(outcome);
                    t.end_reason = Some(s.to_owned());
                    t.error = error;
                    t.ended_at = ts.map(str::to_owned);
                    if dur.is_some() && t.duration_ms.is_none() {
                        t.duration_ms = dur;
                    }
                });
            }
        }
        Outcome::Mapped
    }

    fn tool_result(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let Some(call) = rec.str("/message/toolCallId") else {
            p.unsupported(rec, "message:toolResult", false);
            return Outcome::Unsupported("message:toolResult".into());
        };
        let item = tool_item(call);
        let output = p.body(rec, "/message/content", Render::Text);
        let images = Self::result_images(p, rec, "/message/content");
        let text = String::from_utf8_lossy(&crate::content::render(rec.get("/message/content"), Render::Text)).into_owned();
        let is_error = rec.get("/message/isError").as_bool() == Some(true);
        let created = !p.has(&item);
        if created {
            let name = rec.str("/message/toolName").unwrap_or("unknown");
            let (kind, display, summary) = tool_meta(name, &Value::Null);
            self.tools.insert(call.to_owned(), name.to_owned());
            p.upsert(item.clone(), rec.pos(), ts, ItemBody::ToolCall(Box::new(ToolCall {
                call_id: call.to_owned(), name: name.to_owned(), kind, state: ToolState::Indeterminate, title: None, summary, decision: None,
                input: None, output: None, images: vec![], error: None, output_cleared: None, display, locations: vec![], duration_ms: None, requester: None, started_at: None, ended_at: None,
            })));
        }
        let name = self.tools.get(call).cloned().unwrap_or_default();
        let details = rec.get("/message/details").clone();
        let code = text
            .lines()
            .rev()
            .take(4)
            .find_map(|l| l.trim().strip_prefix("Command exited with code ").and_then(|c| c.trim().parse::<i64>().ok()));
        let diff_text = details.get("patch").or_else(|| details.get("diff")).and_then(Value::as_str).map(str::to_owned);
        let pruned = rec.get("/message/prunedAt").is_number() || rec.get("/message/prunedAt").is_string();
        let dur = rec.u64("/message/durationMs");
        p.tool(&item, |tc| {
            tc.output = output;
            tc.images = images;
            tc.ended_at = ts.map(str::to_owned);
            tc.duration_ms = dur.or(tc.duration_ms);
            // pi 1.6 writes "Command aborted" as the error result of a
            // command the user stopped (Esc), as observed.
            let aborted = is_error && text.trim_start().starts_with("Command aborted");
            tc.state = if aborted {
                ToolState::Interrupted
            } else if is_error {
                ToolState::Failed
            } else {
                ToolState::Succeeded
            };
            if is_error && !aborted {
                tc.error = first_line(&text);
            }
            if pruned {
                tc.output_cleared = Some(true);
            }
            if let Some(ToolDisplay::Shell { exit_code, .. }) = &mut tc.display {
                *exit_code = code;
            }
            if matches!(name.as_str(), "edit" | "ast_edit") {
                if let Some(d) = &diff_text {
                    let (a, r) = tools::diff_counts(d);
                    let path = tc.summary.clone().unwrap_or_default();
                    tc.display = Some(ToolDisplay::Diff { files: vec![FileChange { path, op: FileOp::Modify, move_to: None, added: Some(a), removed: Some(r), diff: Some(crate::content::bounded(d)) }] });
                }
            }
            // omp's ask (18.x): the call is an HTML form; the result's
            // details name each field, its question and the answer.
            if name == "ask" {
                if let Some(list) = details.get("answers").and_then(Value::as_array) {
                    let mut questions = Vec::new();
                    let mut answers = Vec::new();
                    for (i, a) in list.iter().enumerate() {
                        let id = a.get("name").and_then(Value::as_str).map(str::to_owned).unwrap_or(format!("q{i}"));
                        let text = a.get("question").and_then(Value::as_str).unwrap_or_default().to_owned();
                        let given: Vec<String> = match a.get("answer") {
                            Some(Value::String(v)) => vec![v.clone()],
                            Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                            Some(Value::Null) | None => vec![],
                            Some(other) => vec![other.to_string()],
                        };
                        questions.push(Question { id: QuestionId::from(id.clone()), text: text.clone(), header: None, options: vec![], multi_select: None, allows_text: None, secret: None, secret_unknown: None, value_type: None, required: None });
                        answers.push(RecordedAnswer { question_id: Some(QuestionId::from(id)), question: Some(text), answers: given, secret: None });
                    }
                    // `ask.timeout` ran out (19.8.12, observed): omp submits
                    // the form's current values and says so ("No answer
                    // before the timeout; submitted the form's current
                    // values: …"): chosen automatically, with what it took.
                    if text.trim_start().starts_with("No answer before the timeout") {
                        let taken: Vec<String> = answers.iter().flat_map(|a| a.answers.iter().cloned()).collect();
                        let outcome = if taken.is_empty() { RequestOutcome::TimedOut } else { RequestOutcome::AutoSelected };
                        tc.decision = Some(Decision { outcome, label: (!taken.is_empty()).then(|| taken.join(", ")), text: None });
                    }
                    if !questions.is_empty() {
                        tc.display = Some(ToolDisplay::Question { questions, answers });
                    }
                }
            }
            if name == "todo" {
                if let Some(phases) = details.get("phases").and_then(Value::as_array) {
                    let entries: Vec<PlanEntry> = phases
                        .iter()
                        .flat_map(|ph| tools::plan_entries(ph.get("tasks").unwrap_or(&Value::Null), &["content"]))
                        .collect();
                    tc.display = Some(ToolDisplay::Todo { entries, explanation: None });
                }
            }
        });
        if name == "todo" {
            if let Some(ItemBody::ToolCall(tc)) = p.item(&item).map(|i| i.body.clone()) {
                if let Some(ToolDisplay::Todo { entries, .. }) = tc.display {
                    p.set_facts(|f| f.plan = Some(Plan { kind: PlanKind::Todo, entries, explanation: None, updated_at: ts.map(str::to_owned), source_item: Some(item.clone()) }));
                }
            }
        }
        if name == "task" {
            let st = if is_error { TaskState::Failed } else { TaskState::Completed };
            let async_job = details.get("async").is_some();
            p.set_facts(|f| {
                if let Some(t) = f.tasks.get_mut(call) {
                    if async_job {
                        t.background = Some(true);
                        t.kind = TaskKind::BackgroundAgent;
                    } else {
                        t.state = st;
                        t.ended_at = ts.map(str::to_owned);
                    }
                }
            });
            for r in details.get("results").and_then(Value::as_array).into_iter().flatten() {
                if let Some(cid) = r.get("id").and_then(Value::as_str) {
                    let path = self.dir.join(format!("{cid}.jsonl"));
                    self.children.entry(cid.to_owned()).or_insert(Child { key: cid.to_owned(), path, launched_by: Some(item.clone()), task_id: Some(TaskId::from(call)), interim_at: None, ended_at: None });
                }
            }
        }
        if created { Outcome::Mapped } else { Outcome::Merged }
    }

    fn command(p: &mut Projection, rec: &Rec, id: &str, name: &str, args_ptr: &str) -> Outcome {
        let output = p.body(rec, "/message/output", Render::Text);
        let args = rec.str(args_ptr).map(str::to_owned);
        p.upsert(format!("c:{id}"), rec.pos(), rec.str("/timestamp"), ItemBody::Command(CommandEcho { name: name.to_owned(), args, shell: Some(true), output }));
        Outcome::Mapped
    }

    fn message(&mut self, p: &mut Projection, rec: &Rec, id: &str) -> Outcome {
        let role = rec.str("/message/role").unwrap_or("");
        match role {
            "user" => self.user(p, rec, id),
            "assistant" => self.assistant(p, rec, id),
            "toolResult" => self.tool_result(p, rec),
            "bashExecution" => Self::command(p, rec, id, "!", "/message/command"),
            "pythonExecution" => Self::command(p, rec, id, "$", "/message/code"),
            "system" | "developer" => Outcome::Hidden("model_context"),
            "custom" | "hookMessage" => self.custom_message(p, rec, id, "/message"),
            "branchSummary" | "compactionSummary" => Outcome::Hidden("duplicate_of_entry"),
            "fileMention" => {
                let paths: Vec<String> = rec.get("/message/files").as_array().into_iter().flatten().filter_map(|f| f.get("path").and_then(Value::as_str).map(str::to_owned)).collect();
                match self.last_user.clone() {
                    Some(u) => {
                        p.update(&u, |b| {
                            if let ItemBody::UserMessage(m) = b {
                                for path in paths {
                                    m.blocks.push(Block::Mention { path, target: None });
                                }
                            }
                        });
                        Outcome::Merged
                    }
                    None => Outcome::Hidden("model_context"),
                }
            }
            other => {
                let label = format!("message:{other}");
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    fn custom_message(&mut self, p: &mut Projection, rec: &Rec, id: &str, base: &str) -> Outcome {
        let display = rec.get(&format!("{base}/display")).as_bool().unwrap_or(true);
        if !display {
            return Outcome::Hidden("hidden_custom_message");
        }
        let text = String::from_utf8_lossy(&crate::content::render(rec.get(&format!("{base}/content")), Render::Text)).into_owned();
        if text.is_empty() {
            return Outcome::Hidden("hidden_custom_message");
        }
        let label = rec.str(&format!("{base}/customType")).unwrap_or("custom").to_owned();
        p.upsert(
            format!("x:{id}"),
            rec.pos(),
            rec.str("/timestamp"),
            ItemBody::Notice(Notice { text: crate::content::bounded(&text).text.unwrap_or_default(), level: Some(NoticeLevel::Info), source_label: Some(label), attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
        );
        Outcome::Mapped
    }
}

impl Format for Pi {
    /// The window follows the selected model (its setting): looked up again
    /// whenever the model changes, absent for a model the file does not
    /// list.
    fn settle(&mut self, p: &mut Projection) {
        self.complete_asides(p);
        let model = p.info().setting(&SettingCategory::Model).map(|s| s.value.clone());
        if model == self.window_of {
            return;
        }
        let w = match (&model, &self.agent_dir) {
            (Some(m), Some(dir)) => crate::window::pi_like(dir, m),
            _ => None,
        };
        crate::window::apply(p, w);
        self.window_of = model;
    }

    fn label(&self, v: &Value) -> String {
        let t = v.get("type").and_then(Value::as_str).unwrap_or("<untyped>");
        match t {
            "message" => format!("message:{}", v.pointer("/message/role").and_then(Value::as_str).unwrap_or("")),
            "custom" | "custom_message" => format!("{t}:{}", v.get("customType").and_then(Value::as_str).unwrap_or("")),
            other => other.to_owned(),
        }
    }

    fn record(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let t = rec.str("/type").unwrap_or("");
        let ts = rec.str("/timestamp");
        match t {
            "session" => {
                let cwd = rec.str("/cwd").map(str::to_owned);
                let started = ts.map(str::to_owned);
                let title = title_record(t, rec.value);
                p.set_info(|i| {
                    i.cwd = cwd;
                    i.started_at = i.started_at.take().or(started);
                    if let Some(title) = title {
                        i.title = title;
                    }
                });
                if rec.str("/parentSession").is_some() {
                    p.upsert(format!("b{}", rec.offset), rec.pos(), ts, ItemBody::Boundary(Boundary { reason: BoundaryReason::Forked, detail: None, turns_hidden: None }));
                }
                return Outcome::Mapped;
            }
            "title" => {
                if let Some(title) = title_record(t, rec.value) {
                    p.set_info(|i| i.title = title);
                }
                return Outcome::Mapped;
            }
            _ => {}
        }
        let Some(id) = rec.str("/id").map(str::to_owned) else {
            p.unsupported(rec, t.to_owned(), false);
            return Outcome::Unsupported(if t.is_empty() { "<untyped>".into() } else { t.to_owned() });
        };
        // Branch.
        let parent = rec.str("/parentId");
        if let Some(on) = &mut self.path {
            if self.scanned.contains(&id) {
                if !on.contains(&id) {
                    return Outcome::Hidden("off_branch");
                }
            } else if !on.contains(&id) {
                if parent.is_some() && parent == self.leaf.as_deref() || (parent.is_none() && self.leaf.is_none()) {
                    // A new entry continuing the branch.
                    on.insert(id.clone());
                } else if rec.get("/activeLeafId").is_string() {
                    return Outcome::Hidden("off_branch");
                } else {
                    // Written after the scan, off the branch the scan saw: the
                    // branch moved.
                    self.branch_moved = true;
                    return Outcome::Hidden("off_branch");
                }
            }
        }
        self.leaf = match rec.get("/activeLeafId") {
            Value::String(a) => Some(a.clone()),
            _ => Some(id.clone()),
        };
        match t {
            "message" => self.message(p, rec, &id),
            "model_change" => {
                let m = rec.str("/model").map(str::to_owned).or_else(|| {
                    rec.str("/modelId").map(|m| match rec.str("/provider") {
                        Some(pr) => format!("{pr}/{m}"),
                        None => m.to_owned(),
                    })
                });
                if let Some(m) = m {
                    Self::setting(p, rec, SettingCategory::Model, &m, None);
                }
                Outcome::Mapped
            }
            "thinking_level_change" => {
                if let Some(l) = rec.str("/thinkingLevel") {
                    Self::setting(p, rec, SettingCategory::Effort, l, None);
                }
                Outcome::Mapped
            }
            "service_tier_change" => {
                let v = rec.get("/serviceTier");
                let value = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => "default".into(),
                    other => other.to_string(),
                };
                Self::setting(p, rec, SettingCategory::Fast, &value, None);
                Outcome::Mapped
            }
            "mode_change" => {
                if let Some(m) = rec.str("/mode") {
                    Self::setting(p, rec, SettingCategory::Mode, m, None);
                }
                Outcome::Mapped
            }
            // Tokens spent outside the answers (a cache kept warm, a side
            // model's call, a side question): the session's totals only,
            // every counter as an answer's. omp's side question is also an
            // item of its own; its other purposes (`title`, `title-fork`)
            // are not.
            "usage" | "model_usage" => {
                if let Some(u) = rec.get("/usage").as_object() {
                    p.set_info(|i| add_usage(i.usage.get_or_insert_with(Usage::default), u));
                }
                if t == "model_usage" && rec.str("/purpose") == Some("btw") {
                    self.side_question(p, rec, &id);
                }
                Outcome::Mapped
            }
            "compaction" => {
                let summary = p.body(rec, "/summary", Render::Text);
                p.upsert(
                    format!("k:{id}"),
                    rec.pos(),
                    ts,
                    ItemBody::Compaction(Compaction {
                        state: CompactionState::Completed,
                        trigger: if rec.get("/fromHook").as_bool() == Some(true) || rec.get("/fromExtension").as_bool() == Some(true) { Some("extension".into()) } else { None },
                        tokens_before: rec.u64("/tokensBefore"),
                        tokens_after: rec.u64("/tokensAfter"),
                        duration_ms: None,
                        while_idle: None,
                        summary,
                        earlier: None,
                    }),
                );
                Outcome::Mapped
            }
            "branch_summary" => match p.body(rec, "/summary", Render::Text) {
                Some(body) => {
                    p.upsert(format!("s:{id}"), rec.pos(), ts, ItemBody::Recap(Recap { body }));
                    Outcome::Mapped
                }
                None => Outcome::Hidden("empty_recap"),
            },
            "custom" => {
                if rec.str("/customType") == Some("tool_execution_start") {
                    if let Some(call) = rec.str("/data/toolCallId") {
                        p.tool(&tool_item(call), |tc| {
                            if tc.state == ToolState::Preparing {
                                tc.state = ToolState::Running;
                            }
                        });
                    }
                    return Outcome::Merged;
                }
                Outcome::Hidden("extension_state")
            }
            "custom_message" => self.custom_message(p, rec, &id, ""),
            "label" => Outcome::Hidden("label"),
            "session_info" | "title_change" => {
                let name = title_record(t, rec.value).flatten();
                p.set_info(|i| i.title = name);
                Outcome::Mapped
            }
            "reset_boundary" => {
                p.upsert(format!("b:{id}"), rec.pos(), ts, ItemBody::Boundary(Boundary { reason: BoundaryReason::Cleared, detail: None, turns_hidden: None }));
                Outcome::Mapped
            }
            "context_edit" | "ttsr_injection" | "session_init" => Outcome::Hidden("model_context"),
            "credential_pin" => Outcome::Hidden("bookkeeping"),
            other => {
                let label = if other.is_empty() { "<untyped>".to_owned() } else { other.to_owned() };
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    fn wants_reset(&mut self) -> Option<&'static str> {
        std::mem::take(&mut self.branch_moved).then_some("branch_changed")
    }

    fn children(&self) -> Vec<Child> {
        self.children.values().filter(|c| c.path.exists()).cloned().collect()
    }
}
