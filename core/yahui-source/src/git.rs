//! Read-only Git changes (`git.*`, versioned `files.read`;
//! `yahui_protocol::git`, docs/01-overview/01.05-changes.md).
//!
//! - The installed `git` CLI does the work: porcelain v2 and `-z` output
//!   (paths with any bytes), `--no-optional-locks` and
//!   `GIT_OPTIONAL_LOCKS=0` (never the index lock, never a rewrite of the
//!   index while an agent commits), no pager, no prompt, no external diff
//!   or textconv programs, literal pathspecs, never anything that writes or
//!   uses the network. Every run has a timeout and an output cap, runs in
//!   its own process group (killed whole on timeout) and on the blocking
//!   pool, at most [`GIT_CONCURRENT`] at once.
//! - Scope and root are the files protocol's workspace scope: the root is
//!   the workspace's checkout directory; only changes inside it are listed
//!   (a root below the top level lists its subtree, paths relative to it).
//! - Caching: the repository's facts (`rev-parse`) for [`FACTS_TTL`]; one
//!   status run ("probe") is shared by every request and watch for
//!   [`PROBE_FRESH`]; a full status answer is kept per comparison and probe
//!   stamp (HEAD, index entries, refs and the stats of the changed files);
//!   blobs by object id; patches by HEAD, the index file's stat and the
//!   file's stat.
//! - `git.watch`: one poller checks each watched repository (one probe per
//!   repository, whatever the number of watches), at most every
//!   [`GIT_POLL_MS`] and at least ten times as long as the last probe took
//!   (capped at [`GIT_POLL_MAX_MS`]); a changed stamp is one `git.changed`.

use crate::engine::WatchQueue;
use crate::files::{
    err, fill_chunk, io_error, outside_root, sniff, text_mime, with, Ctx, FileService, Sniffed,
};
use serde_json::json;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};
use tracing::debug;
use yahui_protocol::files::{FileRoot, FileScope, FilesReadParams, FilesReadResult, ReadKind};
use yahui_protocol::files::{SNIFF_BYTES, VIEW_MAX_BYTES};
use yahui_protocol::git::*;
use yahui_protocol::{ApiError, ApiErrorCode, Retry, WatchId};

/// `git` processes running at once (the rest wait).
pub const GIT_CONCURRENT: usize = 4;
/// How long a request waits for a slot before `resource_limit`.
pub const SLOT_WAIT: Duration = Duration::from_secs(10);
/// Timeout of a status or a listing diff.
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(60);
/// Timeout of a small query (rev-parse, ls-tree, cat-file, one patch).
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(20);
/// Output kept of a status or listing diff (beyond: truncated).
pub const LIST_OUTPUT_MAX: usize = 64 * 1024 * 1024;
/// How long the repository facts are reused.
pub const FACTS_TTL: Duration = Duration::from_secs(5);
/// How long one status run serves later requests.
pub const PROBE_FRESH: Duration = Duration::from_millis(1000);
/// Bytes of blobs kept in memory.
pub const BLOB_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// Bytes of untracked files read in one status to count their lines.
pub const UNTRACKED_READ_BUDGET: u64 = 32 * 1024 * 1024;
/// Worktree files stat'ed for the stamp.
pub const STAMP_STATS_MAX: usize = 20_000;
/// Test only: the watch poll interval in milliseconds (default
/// [`GIT_POLL_MS`]).
pub const POLL_ENV: &str = "YAHUI_TEST_GIT_POLL_MS";
/// Test only: the `git` program to run (default `git` on `PATH`).
pub const GIT_BIN_ENV: &str = "YAHUI_TEST_GIT_BIN";

// ---------------------------------------------------------------------------
// Running git

struct GitOut {
    stdout: Vec<u8>,
    /// Bytes written to stdout (counted past the cap until `count_max`).
    total: u64,
    truncated: bool,
    code: Option<i32>,
    stderr: String,
}

fn git_failed(reason: &str, msg: String) -> ApiError {
    with(
        err(ApiErrorCode::GitFailed, msg, Retry::Safe),
        "reason",
        json!(reason),
    )
}

/// Runs `git args…` in `cwd`. Keeps at most `keep` bytes of stdout; reads
/// on (counting) until `count_max`, then stops it (`truncated`).
fn run_git(
    program: &Path,
    cwd: &Path,
    args: &[OsString],
    timeout: Duration,
    keep: usize,
    count_max: usize,
) -> Result<GitOut, ApiError> {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd)
        .args([
            "--no-optional-locks",
            "-c",
            "core.quotepath=false",
            "-c",
            "color.ui=false",
            "-c",
            "diff.relative=false",
        ])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("LC_ALL", "C")
        .env("GIT_ADVICE", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_NAMESPACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            git_missing(program)
        } else {
            git_failed("spawn", format!("cannot run git: {e}"))
        }
    })?;
    let pid = child.id() as i32;
    let timed_out = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let watchdog = {
        let timed_out = timed_out.clone();
        std::thread::spawn(move || {
            if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = done_rx.recv_timeout(timeout) {
                timed_out.store(true, Ordering::SeqCst);
                // SAFETY: kill(2) on the child's own process group.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
        })
    };
    let mut err_pipe = child.stderr.take().expect("piped");
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut err_pipe).take(64 * 1024).read_to_end(&mut buf);
        // Drain the rest so git never blocks on a full pipe.
        let _ = std::io::copy(&mut err_pipe, &mut std::io::sink());
        String::from_utf8_lossy(&buf).into_owned()
    });
    let mut out = child.stdout.take().expect("piped");
    let mut stdout = Vec::new();
    let mut total: u64 = 0;
    let mut truncated = false;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                if stdout.len() < keep {
                    let take = n.min(keep - stdout.len());
                    stdout.extend_from_slice(&buf[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
                if total as usize > count_max {
                    truncated = true;
                    // SAFETY: as above.
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    drop(out);
    let status = child.wait();
    let _ = done_tx.send(());
    let _ = watchdog.join();
    let stderr = err_reader.join().unwrap_or_default();
    if timed_out.load(Ordering::SeqCst) {
        return Err(git_failed(
            "timeout",
            format!("git took longer than {} s", timeout.as_secs()),
        ));
    }
    Ok(GitOut {
        stdout,
        total,
        truncated,
        code: status.ok().and_then(|s| s.code()),
        stderr,
    })
}

fn git_missing(program: &Path) -> ApiError {
    with(
        with(
            err(
                ApiErrorCode::GitUnavailable,
                format!(
                    "git is not installed on this machine ({})",
                    program.display()
                ),
                Retry::UserAction,
            ),
            "reason",
            json!("missing"),
        ),
        "min",
        json!(format!("{}.{}", GIT_MIN_VERSION.0, GIT_MIN_VERSION.1)),
    )
}

fn args<I, S>(it: I) -> Vec<OsString>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    it.into_iter().map(Into::into).collect()
}

/// A failed run as an error: "not a git repository" and "dubious ownership"
/// get their own codes.
fn exit_error(o: &GitOut, what: &str) -> ApiError {
    let first = o.stderr.lines().next().unwrap_or("").to_owned();
    if o.stderr.contains("not a git repository") {
        return not_a_repo("no_repository", "the root is not in a Git repository");
    }
    if o.stderr.contains("dubious ownership") || o.stderr.contains("unsafe repository") {
        return not_a_repo(
            "unsafe_directory",
            "git refuses this repository: it belongs to another user (safe.directory)",
        );
    }
    with(
        git_failed("exit", format!("git {what} failed: {first}")),
        "stderr",
        json!(first),
    )
}

fn not_a_repo(reason: &str, msg: &str) -> ApiError {
    with(
        err(ApiErrorCode::NotARepository, msg, Retry::Never),
        "reason",
        json!(reason),
    )
}

fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let v = s.trim().strip_prefix("git version ")?;
    let mut it = v
        .split(|c: char| !c.is_ascii_digit())
        .filter(|x| !x.is_empty());
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    Some((a, b, c))
}

// ---------------------------------------------------------------------------
// State

/// What `rev-parse` says about a root.
#[derive(Debug, Clone)]
struct Facts {
    top: PathBuf,
    common: PathBuf,
    /// Stats of the config files (sparse checkout is a config switch).
    config: String,
    /// The root relative to `top` (`""` or ending with `/`).
    prefix: String,
    git_dir: PathBuf,
    linked: bool,
    submodule: bool,
    sparse: bool,
    shallow: bool,
}

/// One parsed `git status --porcelain=v2`.
#[derive(Debug, Clone, Default)]
struct Status {
    head: Option<String>,
    branch: Option<String>,
    upstream: Option<String>,
    ahead: Option<u64>,
    behind: Option<u64>,
    entries: Vec<StatusEntry>,
    truncated: bool,
}

#[derive(Debug, Clone)]
enum StatusEntry {
    /// `1` and `2` lines: index (`x`) and work tree (`y`) states.
    Changed {
        x: u8,
        y: u8,
        path: Vec<u8>,
    },
    Unmerged {
        submodule: bool,
        path: Vec<u8>,
    },
    Untracked {
        path: Vec<u8>,
    },
}

impl StatusEntry {
    fn path(&self) -> &[u8] {
        match self {
            StatusEntry::Changed { path, .. }
            | StatusEntry::Unmerged { path, .. }
            | StatusEntry::Untracked { path } => path,
        }
    }
}

/// `for-each-ref` of the base candidates and the current branch.
#[derive(Debug, Clone, Default)]
struct Refs {
    /// refname → (symref target, object id).
    refs: HashMap<String, (String, String)>,
    /// The current branch's upstream remote.
    upstream_remote: Option<String>,
}

#[derive(Debug, Clone)]
struct Probe {
    started: Instant,
    at: Instant,
    took: Duration,
    stamp: String,
    status: Arc<Status>,
    refs: Arc<Refs>,
}

#[derive(Default)]
struct RepoInner {
    facts: Option<(Instant, Arc<Facts>)>,
    probe: Option<Probe>,
    /// (comparison, explicit base) → answer for a stamp.
    results: HashMap<(Comparison, Option<String>), (String, Arc<GitStatusResult>)>,
}

/// Per repository root: the facts, the last probe and the answers.
#[derive(Default)]
struct Repo {
    /// One status computation at a time per root.
    flight: tokio::sync::Mutex<()>,
    inner: Mutex<RepoInner>,
}

/// One `git.watch`.
struct Watch {
    queue: Arc<WatchQueue>,
    scope: FileScope,
    root: FileRoot,
    dir: PathBuf,
    last: String,
}

/// A side looked up in Git: mode, object id, size.
#[derive(Debug, Clone)]
struct Blob {
    mode: String,
    oid: String,
    kind: String,
    size: u64,
}

pub struct GitState {
    program: Mutex<PathBuf>,
    slots: Arc<Semaphore>,
    version_ok: Mutex<Option<(Instant, Result<(), ApiError>)>>,
    repos: Mutex<HashMap<PathBuf, Arc<Repo>>>,
    blobs: Mutex<(HashMap<String, Arc<Vec<u8>>>, VecDeque<String>, usize)>,
    patches: Mutex<(HashMap<String, Arc<GitDiffResult>>, VecDeque<String>)>,
    watches: Mutex<Vec<Watch>>,
    poller: Mutex<bool>,
    next_watch: Mutex<u64>,
    poll: Mutex<Duration>,
}

impl GitState {
    pub fn new() -> GitState {
        GitState {
            program: Mutex::new(
                std::env::var_os(GIT_BIN_ENV)
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("git")),
            ),
            slots: Arc::new(Semaphore::new(GIT_CONCURRENT)),
            version_ok: Mutex::new(None),
            repos: Mutex::new(HashMap::new()),
            blobs: Mutex::new((HashMap::new(), VecDeque::new(), 0)),
            patches: Mutex::new((HashMap::new(), VecDeque::new())),
            watches: Mutex::new(Vec::new()),
            poller: Mutex::new(false),
            next_watch: Mutex::new(0),
            poll: Mutex::new(
                std::env::var(POLL_ENV)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .map(Duration::from_millis)
                    .unwrap_or(Duration::from_millis(GIT_POLL_MS)),
            ),
        }
    }

    fn repo(&self, dir: &Path) -> Arc<Repo> {
        self.repos
            .lock()
            .unwrap()
            .entry(dir.to_owned())
            .or_default()
            .clone()
    }
}

impl Default for GitState {
    fn default() -> Self {
        GitState::new()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn stat_key(m: &std::fs::Metadata) -> String {
    format!("{}.{}-{}-{}", m.mtime(), m.mtime_nsec(), m.size(), m.ino())
}

/// Lossy UTF-8 of a repository path relative to the root (`prefix`
/// stripped); `None` when it lies outside the root.
fn rel(path: &[u8], prefix: &str) -> Option<String> {
    let p = path.strip_prefix(prefix.as_bytes())?;
    Some(String::from_utf8_lossy(p).into_owned())
}

fn tokens(b: &[u8], truncated: bool) -> Vec<&[u8]> {
    let mut t: Vec<&[u8]> = b.split(|c| *c == 0).collect();
    // The last token is empty after a final NUL, or incomplete when the
    // output was cut.
    if t.last().is_some_and(|l| l.is_empty()) || truncated {
        t.pop();
    }
    t
}

fn parse_status(b: &[u8], truncated: bool) -> Status {
    let mut s = Status {
        truncated,
        ..Default::default()
    };
    let t = tokens(b, truncated);
    let mut i = 0;
    while i < t.len() {
        let line = t[i];
        i += 1;
        if let Some(h) = line.strip_prefix(b"# ") {
            let h = String::from_utf8_lossy(h);
            let (k, v) = h.split_once(' ').unwrap_or((&h, ""));
            match k {
                "branch.oid" if v != "(initial)" => s.head = Some(v.to_owned()),
                "branch.head" if v != "(detached)" => s.branch = Some(v.to_owned()),
                "branch.upstream" => s.upstream = Some(v.to_owned()),
                "branch.ab" => {
                    let mut it = v.split(' ');
                    s.ahead = it
                        .next()
                        .and_then(|a| a.trim_start_matches('+').parse().ok());
                    s.behind = it
                        .next()
                        .and_then(|b| b.trim_start_matches('-').parse().ok());
                }
                _ => {}
            }
            continue;
        }
        let fields = |n: usize| -> Vec<&[u8]> { line.splitn(n, |c| *c == b' ').collect() };
        match line.first() {
            Some(b'1') => {
                let f = fields(9);
                if f.len() == 9 && f[1].len() == 2 {
                    s.entries.push(StatusEntry::Changed {
                        x: f[1][0],
                        y: f[1][1],
                        path: f[8].to_vec(),
                    });
                }
            }
            Some(b'2') => {
                let f = fields(10);
                // The original path follows as its own token.
                if i < t.len() {
                    i += 1;
                } else {
                    continue;
                }
                if f.len() == 10 && f[1].len() == 2 {
                    s.entries.push(StatusEntry::Changed {
                        x: f[1][0],
                        y: f[1][1],
                        path: f[9].to_vec(),
                    });
                }
            }
            Some(b'u') => {
                let f = fields(11);
                if f.len() == 11 {
                    s.entries.push(StatusEntry::Unmerged {
                        submodule: f[2].first() == Some(&b'S'),
                        path: f[10].to_vec(),
                    });
                }
            }
            Some(b'?') => {
                if let Some(p) = line.strip_prefix(b"? ") {
                    s.entries.push(StatusEntry::Untracked { path: p.to_vec() });
                }
            }
            _ => {}
        }
    }
    s
}

/// One entry of `git diff --raw --numstat -z`.
#[derive(Debug, Clone)]
struct DiffEntry {
    status: u8,
    old_mode: String,
    new_mode: String,
    old_path: Option<Vec<u8>>,
    path: Vec<u8>,
    add: Option<u64>,
    del: Option<u64>,
    binary: bool,
}

fn parse_raw_numstat(b: &[u8], truncated: bool) -> Vec<DiffEntry> {
    let t = tokens(b, truncated);
    let mut out: Vec<DiffEntry> = Vec::new();
    let mut by_path: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut i = 0;
    // Raw records first.
    while i < t.len() && t[i].first() == Some(&b':') {
        let h = String::from_utf8_lossy(&t[i][1..]).into_owned();
        i += 1;
        let f: Vec<&str> = h.split(' ').collect();
        if f.len() < 5 || i >= t.len() {
            break;
        }
        let status = f[4].as_bytes().first().copied().unwrap_or(b'X');
        let (old_path, path) = if matches!(status, b'R' | b'C') {
            if i + 1 >= t.len() {
                break;
            }
            let r = (Some(t[i].to_vec()), t[i + 1].to_vec());
            i += 2;
            r
        } else {
            let r = (None, t[i].to_vec());
            i += 1;
            r
        };
        by_path.insert(path.clone(), out.len());
        out.push(DiffEntry {
            status,
            old_mode: f[0].to_owned(),
            new_mode: f[1].to_owned(),
            old_path,
            path,
            add: None,
            del: None,
            binary: false,
        });
    }
    // Then numstat records: `a\td\tpath` or `a\td\t` + old + new.
    while i < t.len() {
        let rec = t[i];
        i += 1;
        let mut parts = rec.splitn(3, |c| *c == b'\t');
        let (Some(a), Some(d), Some(p)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = if p.is_empty() {
            // The old path, then the new one.
            let new = t.get(i + 1).map(|x| x.to_vec());
            i += 2;
            match new {
                Some(n) => n,
                None => break,
            }
        } else {
            p.to_vec()
        };
        if let Some(&k) = by_path.get(&path) {
            let e = &mut out[k];
            if a == b"-" && d == b"-" {
                e.binary = true;
            } else {
                e.add = std::str::from_utf8(a).ok().and_then(|x| x.parse().ok());
                e.del = std::str::from_utf8(d).ok().and_then(|x| x.parse().ok());
            }
        }
    }
    out
}

fn diff_status(c: u8) -> Option<ChangeStatus> {
    Some(match c {
        b'A' => ChangeStatus::Added,
        b'M' => ChangeStatus::Modified,
        b'D' => ChangeStatus::Deleted,
        b'R' => ChangeStatus::Renamed,
        b'C' => ChangeStatus::Copied,
        b'T' => ChangeStatus::TypeChanged,
        b'U' => ChangeStatus::Unmerged,
        _ => return None,
    })
}

/// Lines of a text (a last line without newline counts).
fn count_lines(b: &[u8]) -> u64 {
    let n = b.iter().filter(|c| **c == b'\n').count() as u64;
    n + u64::from(b.last().is_some_and(|c| *c != b'\n'))
}

/// A revision a client names: no option-like or control characters.
fn valid_rev(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.starts_with('-')
        && !s.chars().any(|c| c.is_control() || c == ' ')
}

impl FileService {
    /// Runs a git job on the blocking pool, bounded by its own slots.
    pub(crate) async fn git_blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&FileService) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let permit = tokio::time::timeout(SLOT_WAIT, self.git.slots.clone().acquire_owned())
            .await
            .map_err(|_| {
                err(
                    ApiErrorCode::ResourceLimit,
                    "the machine's git queries are busy",
                    Retry::Safe,
                )
            })?
            .expect("semaphore is never closed");
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let r = this.git_check().and_then(|_| f(&this));
            drop(permit);
            r
        })
        .await
        .map_err(|e| git_failed("panic", e.to_string()))?
    }

    /// Test only: run another program as `git` (e.g. a missing one).
    pub fn set_git_program(&self, p: impl Into<PathBuf>) {
        *self.git.program.lock().unwrap() = p.into();
        *self.git.version_ok.lock().unwrap() = None;
    }

    /// Test only: how often watched repositories may be checked.
    pub fn set_git_poll_interval(&self, d: Duration) {
        *self.git.poll.lock().unwrap() = d;
    }

    fn git(
        &self,
        cwd: &Path,
        a: Vec<OsString>,
        timeout: Duration,
        keep: usize,
    ) -> Result<GitOut, ApiError> {
        let program = self.git.program.lock().unwrap().clone();
        run_git(&program, cwd, &a, timeout, keep, keep)
    }

    /// `git --version` once a minute: missing or too old is
    /// `git_unavailable`.
    fn git_check(&self) -> Result<(), ApiError> {
        if let Some((at, r)) = self.git.version_ok.lock().unwrap().as_ref() {
            if at.elapsed() < Duration::from_secs(60) {
                return r.clone();
            }
        }
        let program = self.git.program.lock().unwrap().clone();
        let r = match run_git(
            &program,
            Path::new("/"),
            &args(["--version"]),
            QUERY_TIMEOUT,
            4096,
            4096,
        ) {
            Err(e) => Err(e),
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stdout).into_owned();
                match parse_version(&text) {
                    Some((a, b, _)) if (a, b) >= GIT_MIN_VERSION => Ok(()),
                    v => Err(with(
                        with(
                            with(
                                err(
                                    ApiErrorCode::GitUnavailable,
                                    format!(
                                        "git on this machine is too old ({}); {}.{} or newer is needed",
                                        text.trim(),
                                        GIT_MIN_VERSION.0,
                                        GIT_MIN_VERSION.1
                                    ),
                                    Retry::UserAction,
                                ),
                                "reason",
                                json!("too_old"),
                            ),
                            "version",
                            json!(v.map(|(a, b, c)| format!("{a}.{b}.{c}"))
                                .unwrap_or_else(|| text.trim().to_owned())),
                        ),
                        "min",
                        json!(format!("{}.{}", GIT_MIN_VERSION.0, GIT_MIN_VERSION.1)),
                    )),
                }
            }
        };
        *self.git.version_ok.lock().unwrap() = Some((Instant::now(), r.clone()));
        r
    }

    /// The workspace root of a git request (link scopes have no repository).
    fn git_root(&self, ctx: &Ctx, scope: &FileScope) -> Result<(FileRoot, PathBuf), ApiError> {
        if !matches!(scope, FileScope::Workspace { .. }) {
            return Err(err(
                ApiErrorCode::Unknown("invalid_params".into()),
                "Git changes need a workspace scope",
                Retry::Never,
            ));
        }
        let r = self.resolve_scope(ctx, scope)?;
        let dir = r.dir.clone().expect("a workspace has a directory");
        Ok((r.root, dir))
    }

    fn facts(&self, dir: &Path) -> Result<Arc<Facts>, ApiError> {
        let repo = self.git.repo(dir);
        if let Some((at, f)) = repo.inner.lock().unwrap().facts.as_ref() {
            if at.elapsed() < FACTS_TTL && config_key(&f.git_dir, &f.common) == f.config {
                return Ok(f.clone());
            }
        }
        let o = self.git(
            dir,
            args([
                "rev-parse",
                "--is-bare-repository",
                "--is-inside-work-tree",
                "--absolute-git-dir",
                "--git-common-dir",
                "--is-shallow-repository",
            ]),
            QUERY_TIMEOUT,
            64 * 1024,
        )?;
        if o.code != Some(0) {
            return Err(exit_error(&o, "rev-parse"));
        }
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        let l: Vec<&str> = text.lines().collect();
        if l.len() < 5 {
            return Err(git_failed(
                "parse",
                format!("unexpected rev-parse output: {text}"),
            ));
        }
        if l[0] == "true" {
            return Err(not_a_repo("bare", "the root is a bare repository"));
        }
        if l[1] != "true" {
            return Err(not_a_repo(
                "no_work_tree",
                "the root is not inside a work tree (a .git directory?)",
            ));
        }
        let git_dir = PathBuf::from(l[2]);
        let common = {
            let c = PathBuf::from(l[3]);
            let c = if c.is_absolute() { c } else { dir.join(c) };
            std::fs::canonicalize(&c).unwrap_or(c)
        };
        let shallow = l[4] == "true";
        let o = self.git(
            dir,
            args([
                "rev-parse",
                "--show-toplevel",
                "--show-prefix",
                "--show-superproject-working-tree",
            ]),
            QUERY_TIMEOUT,
            64 * 1024,
        )?;
        if o.code != Some(0) {
            return Err(exit_error(&o, "rev-parse"));
        }
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        let mut l = text.split('\n');
        let top = PathBuf::from(l.next().unwrap_or(""));
        let prefix = l.next().unwrap_or("").to_owned();
        let submodule = l.next().is_some_and(|s| !s.is_empty());
        let o = self.git(
            dir,
            args(["config", "--get", "--bool", "core.sparseCheckout"]),
            QUERY_TIMEOUT,
            4096,
        )?;
        let sparse = String::from_utf8_lossy(&o.stdout).trim() == "true";
        let canon_git = std::fs::canonicalize(&git_dir).unwrap_or(git_dir.clone());
        let f = Arc::new(Facts {
            top: std::fs::canonicalize(&top).unwrap_or(top),
            config: config_key(&git_dir, &common),
            common: common.clone(),
            prefix,
            linked: canon_git != common,
            git_dir,
            submodule,
            sparse,
            shallow,
        });
        repo.inner.lock().unwrap().facts = Some((Instant::now(), f.clone()));
        Ok(f)
    }

    /// One status run and the base candidates' refs, with its stamp.
    fn probe(&self, dir: &Path, facts: &Facts) -> Result<Probe, ApiError> {
        let start = Instant::now();
        let mut a = args([
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ]);
        if !facts.prefix.is_empty() {
            a.extend(args(["--", "."]));
        }
        let o = self.git(dir, a, STATUS_TIMEOUT, LIST_OUTPUT_MAX)?;
        if o.code != Some(0) {
            return Err(exit_error(&o, "status"));
        }
        let status = parse_status(&o.stdout, o.truncated);
        let mut fr = args([
            "for-each-ref",
            "--format=%(refname)%00%(symref)%00%(objectname)%00%(upstream:remotename)",
            "refs/remotes/*/HEAD",
            "refs/heads/main",
            "refs/heads/master",
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
        ]);
        if let Some(b) = &status.branch {
            fr.push(format!("refs/heads/{b}").into());
        }
        let r = self.git(dir, fr, QUERY_TIMEOUT, 1024 * 1024)?;
        let mut refs = Refs::default();
        if r.code == Some(0) {
            for line in String::from_utf8_lossy(&r.stdout).lines() {
                let f: Vec<&str> = line.split('\0').collect();
                if f.len() < 4 {
                    continue;
                }
                if status
                    .branch
                    .as_deref()
                    .map(|b| format!("refs/heads/{b}"))
                    .as_deref()
                    == Some(f[0])
                    && !f[3].is_empty()
                {
                    refs.upstream_remote = Some(f[3].to_owned());
                }
                refs.refs
                    .insert(f[0].to_owned(), (f[1].to_owned(), f[2].to_owned()));
            }
        }
        // The stamp: the status bytes, the refs, the index file's stat and
        // the stats of the files the status names (an edit of a file that
        // is already modified changes no status line).
        let mut h = Sha256::new();
        h.update(&o.stdout);
        h.update(&r.stdout);
        h.update(facts.top.as_os_str().as_bytes());
        h.update(facts.config.as_bytes());
        h.update(format!("{:?}", operation(&facts.git_dir)).as_bytes());
        for e in status.entries.iter().take(STAMP_STATS_MAX) {
            h.update(e.path());
            h.update([0]);
            let p = facts.top.join(std::ffi::OsStr::from_bytes(e.path()));
            match std::fs::symlink_metadata(&p) {
                Ok(m) => h.update(stat_key(&m).as_bytes()),
                Err(_) => h.update(b"-"),
            }
        }
        let stamp = hex(&h.finalize()[..12]);
        let took = start.elapsed();
        debug!(dir = %dir.display(), ?took, entries = status.entries.len(), "git probe");
        Ok(Probe {
            started: start,
            at: Instant::now(),
            took,
            stamp,
            status: Arc::new(status),
            refs: Arc::new(refs),
        })
    }

    /// The last probe when it started after `since` (a request: a probe
    /// another request ran while this one waited), or, without `since`,
    /// when it is younger than [`PROBE_FRESH`]; else a new one (stored).
    fn fresh_probe(
        &self,
        dir: &Path,
        facts: &Facts,
        since: Option<Instant>,
    ) -> Result<Probe, ApiError> {
        let repo = self.git.repo(dir);
        if let Some(p) = repo.inner.lock().unwrap().probe.as_ref() {
            let fresh = match since {
                Some(t) => p.started >= t,
                None => p.at.elapsed() < PROBE_FRESH,
            };
            if fresh {
                return Ok(p.clone());
            }
        }
        let p = self.probe(dir, facts)?;
        repo.inner.lock().unwrap().probe = Some(p.clone());
        Ok(p)
    }

    /// The base of the branch comparison: (requested, ref, oid) or why none.
    fn base(
        &self,
        dir: &Path,
        probe: &Probe,
        requested: Option<&str>,
    ) -> Result<BranchBase, ApiError> {
        let mut b = BranchBase {
            requested: requested.map(str::to_owned),
            ..Default::default()
        };
        let Some(head) = probe.status.head.clone() else {
            b.unavailable = Some("unborn".into());
            return Ok(b);
        };
        let target: Option<(String, String)> = match requested {
            Some(r) => {
                if !valid_rev(r) {
                    b.unavailable = Some("base_not_found".into());
                    return Ok(b);
                }
                match self.rev_commit(dir, r)? {
                    Some(oid) => Some((r.to_owned(), oid)),
                    None => {
                        b.unavailable = Some("base_not_found".into());
                        return Ok(b);
                    }
                }
            }
            None => {
                let refs = &probe.refs.refs;
                let pick = |name: &str| -> Option<(String, String)> {
                    let (sym, oid) = refs.get(name)?;
                    let r = if sym.is_empty() { name } else { sym.as_str() };
                    Some((r.to_owned(), oid.clone()))
                };
                let mut found = probe
                    .refs
                    .upstream_remote
                    .as_ref()
                    .and_then(|r| pick(&format!("refs/remotes/{r}/HEAD")));
                for c in [
                    "refs/remotes/origin/HEAD",
                    "refs/heads/main",
                    "refs/heads/master",
                    "refs/remotes/origin/main",
                    "refs/remotes/origin/master",
                ] {
                    if found.is_some() {
                        break;
                    }
                    found = pick(c);
                }
                found
            }
        };
        let Some((name, oid)) = target else {
            b.unavailable = Some("no_base".into());
            return Ok(b);
        };
        b.ref_name = Some(name);
        let o = self.git(
            dir,
            args(["merge-base", head.as_str(), oid.as_str()]),
            QUERY_TIMEOUT,
            4096,
        )?;
        match o.code {
            Some(0) => {
                b.merge_base = Some(String::from_utf8_lossy(&o.stdout).trim().to_owned());
            }
            Some(1) => b.unavailable = Some("no_merge_base".into()),
            _ => return Err(exit_error(&o, "merge-base")),
        }
        Ok(b)
    }

    /// A revision naming a commit, as its object id (`None`: no such commit).
    fn rev_commit(&self, dir: &Path, rev: &str) -> Result<Option<String>, ApiError> {
        let o = self.git(
            dir,
            args([
                "rev-parse".to_owned(),
                "--verify".to_owned(),
                "--quiet".to_owned(),
                format!("{rev}^{{commit}}"),
            ]),
            QUERY_TIMEOUT,
            4096,
        )?;
        Ok((o.code == Some(0))
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty()))
    }

    fn diff_list(
        &self,
        dir: &Path,
        facts: &Facts,
        head: &[&str],
    ) -> Result<(Vec<DiffEntry>, bool), ApiError> {
        let mut a = args([
            "diff",
            "--raw",
            "--numstat",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
        ]);
        a.extend(args(head.iter().copied()));
        if !facts.prefix.is_empty() {
            a.extend(args(["--", "."]));
        }
        let o = self.git(dir, a, STATUS_TIMEOUT, LIST_OUTPUT_MAX)?;
        if o.code != Some(0) {
            return Err(exit_error(&o, "diff"));
        }
        Ok((parse_raw_numstat(&o.stdout, o.truncated), o.truncated))
    }

    fn status_blocking(
        &self,
        root: FileRoot,
        dir: &Path,
        comparison: Comparison,
        requested: Option<String>,
        asked: Instant,
    ) -> Result<GitStatusResult, ApiError> {
        let facts = self.facts(dir)?;
        let probe = self.fresh_probe(dir, &facts, Some(asked))?;
        let repo = self.git.repo(dir);
        let key = (comparison.clone(), requested.clone());
        if let Some((stamp, r)) = repo.inner.lock().unwrap().results.get(&key) {
            if stamp == &probe.stamp && &r.root == &root {
                return Ok((**r).clone());
            }
        }
        let st = &probe.status;
        let prefix = facts.prefix.as_str();
        let base = self.base(dir, &probe, requested.as_deref())?;

        // Uncommitted counts from the status lines.
        let mut counts = ChangeCounts::default();
        let mut uncommitted: HashSet<&[u8]> = HashSet::new();
        let mut untracked: Vec<&[u8]> = Vec::new();
        let mut unmerged: Vec<(&[u8], bool)> = Vec::new();
        for e in &st.entries {
            if rel(e.path(), prefix).is_none() {
                continue;
            }
            uncommitted.insert(e.path());
            match e {
                StatusEntry::Changed { x, y, .. } => {
                    counts.staged += u64::from(*x != b'.');
                    counts.unstaged += u64::from(*y != b'.');
                }
                StatusEntry::Unmerged { submodule, path } => {
                    counts.conflicted += 1;
                    unmerged.push((path, *submodule));
                }
                StatusEntry::Untracked { path } => {
                    counts.untracked += 1;
                    untracked.push(path);
                }
            }
        }
        counts.uncommitted = uncommitted.len() as u64;

        let mut files: Vec<ChangedFile> = Vec::new();
        let mut truncated = st.truncated;
        let size_of = |p: &[u8]| -> Option<u64> {
            let m =
                std::fs::symlink_metadata(facts.top.join(std::ffi::OsStr::from_bytes(p))).ok()?;
            (!m.is_dir()).then(|| m.len())
        };
        let side = |v: FileVersion, p: &[u8]| -> Option<Side> {
            Some(Side {
                version: v,
                path: rel(p, prefix)?,
            })
        };
        let mut budget = UNTRACKED_READ_BUDGET;
        let mut untracked_file = |p: &[u8], section: Section| -> Option<ChangedFile> {
            let path = rel(p, prefix)?;
            let full = facts.top.join(std::ffi::OsStr::from_bytes(p));
            let m = std::fs::symlink_metadata(&full).ok();
            let size = m.as_ref().filter(|m| !m.is_dir()).map(|m| m.len());
            let mut f = ChangedFile {
                path: path.clone(),
                old_path: None,
                section,
                status: ChangeStatus::Untracked,
                additions: None,
                deletions: None,
                binary: false,
                submodule: m.as_ref().is_some_and(|m| m.is_dir()),
                size,
                old: None,
                new: Some(Side {
                    version: FileVersion::Worktree,
                    path,
                }),
            };
            if let Some(m) = m.filter(|m| m.is_file()) {
                if m.len() <= UNTRACKED_COUNT_MAX && m.len() <= budget {
                    budget -= m.len();
                    if let Ok(b) = std::fs::read(&full) {
                        match sniff(&b[..b.len().min(SNIFF_BYTES)]) {
                            Sniffed::Text(..) => {
                                f.additions = Some(count_lines(&b));
                                f.deletions = Some(0);
                            }
                            _ => f.binary = true,
                        }
                    }
                } else {
                    let mut head = vec![0u8; SNIFF_BYTES];
                    if let Ok(mut fh) = std::fs::File::open(&full) {
                        let n = fh.read(&mut head).unwrap_or(0);
                        f.binary = !matches!(sniff(&head[..n]), Sniffed::Text(..));
                    }
                }
            }
            Some(f)
        };
        let from_diff = |e: &DiffEntry,
                         section: Section,
                         old_v: FileVersion,
                         new_v: FileVersion|
         -> Option<ChangedFile> {
            let status = diff_status(e.status)?;
            let path = rel(&e.path, prefix)?;
            let submodule = e.old_mode == "160000" || e.new_mode == "160000";
            let old_p = e.old_path.as_deref().unwrap_or(&e.path);
            let (old, new) = match status {
                ChangeStatus::Added => (None, side(new_v, &e.path)),
                ChangeStatus::Deleted => (side(old_v, old_p), None),
                _ => (side(old_v, old_p), side(new_v, &e.path)),
            };
            let counted = !e.binary && !submodule;
            Some(ChangedFile {
                path,
                old_path: e.old_path.as_deref().and_then(|p| rel(p, prefix)),
                section,
                status,
                additions: e.add.filter(|_| counted),
                deletions: e.del.filter(|_| counted),
                binary: e.binary,
                submodule,
                size: if new.is_some() {
                    size_of(&e.path)
                } else {
                    None
                },
                old,
                new,
            })
        };

        match comparison {
            Comparison::Branch => {
                if let Some(mb) = &base.merge_base {
                    let (list, t) = self.diff_list(dir, &facts, &["-M", mb.as_str()])?;
                    truncated |= t;
                    let mut seen: HashSet<Vec<u8>> = HashSet::new();
                    for e in &list {
                        if e.status == b'U' {
                            continue;
                        }
                        seen.insert(e.path.clone());
                        if let Some(f) = from_diff(
                            e,
                            Section::Branch,
                            FileVersion::Commit { commit: mb.clone() },
                            FileVersion::Worktree,
                        ) {
                            files.push(f);
                        }
                    }
                    for p in &untracked {
                        if seen.insert(p.to_vec()) {
                            if let Some(f) = untracked_file(p, Section::Branch) {
                                files.push(f);
                            }
                        }
                    }
                    counts.branch = Some(seen.len() as u64);
                }
            }
            _ => {
                for (p, submodule) in &unmerged {
                    let Some(path) = rel(p, prefix) else { continue };
                    files.push(ChangedFile {
                        path: path.clone(),
                        old_path: None,
                        section: Section::Conflicted,
                        status: ChangeStatus::Unmerged,
                        additions: None,
                        deletions: None,
                        binary: false,
                        submodule: *submodule,
                        size: size_of(p),
                        old: st.head.is_some().then(|| Side {
                            version: FileVersion::Head,
                            path: path.clone(),
                        }),
                        new: size_of(p).map(|_| Side {
                            version: FileVersion::Worktree,
                            path: path.clone(),
                        }),
                    });
                }
                if counts.staged > 0 {
                    let (list, t) = self.diff_list(dir, &facts, &["--cached", "-M"])?;
                    truncated |= t;
                    for e in list.iter().filter(|e| e.status != b'U') {
                        if let Some(f) =
                            from_diff(e, Section::Staged, FileVersion::Head, FileVersion::Index)
                        {
                            files.push(f);
                        }
                    }
                }
                if counts.unstaged > 0 {
                    let (list, t) = self.diff_list(dir, &facts, &[])?;
                    truncated |= t;
                    for e in list.iter().filter(|e| e.status != b'U') {
                        if let Some(f) = from_diff(
                            e,
                            Section::Unstaged,
                            FileVersion::Index,
                            FileVersion::Worktree,
                        ) {
                            files.push(f);
                        }
                    }
                }
                for p in &untracked {
                    if let Some(f) = untracked_file(p, Section::Untracked) {
                        files.push(f);
                    }
                }
                // The branch count: names only.
                if let Some(mb) = &base.merge_base {
                    let mut a = args(["diff", "--name-only", "-z", "--no-ext-diff", mb.as_str()]);
                    if !prefix.is_empty() {
                        a.extend(args(["--", "."]));
                    }
                    let o = self.git(dir, a, STATUS_TIMEOUT, LIST_OUTPUT_MAX)?;
                    if o.code == Some(0) {
                        let mut seen: HashSet<&[u8]> =
                            tokens(&o.stdout, o.truncated).into_iter().collect();
                        seen.extend(untracked.iter().copied());
                        counts.branch = Some(seen.len() as u64);
                    }
                }
            }
        }
        files.sort_by(|a, b| {
            a.section
                .cmp(&b.section)
                .then_with(|| a.path.as_bytes().cmp(b.path.as_bytes()))
        });
        let total = files.len() as u64;
        if files.len() > CHANGES_MAX {
            files.truncate(CHANGES_MAX);
            truncated = true;
        }
        let result = GitStatusResult {
            root,
            comparison,
            repo: RepoState {
                top_level: facts.top.to_string_lossy().into_owned(),
                prefix: facts.prefix.clone(),
                head: st.head.clone(),
                branch: st.branch.clone(),
                detached: st.branch.is_none(),
                unborn: st.head.is_none(),
                upstream: st.upstream.clone(),
                ahead: st.ahead,
                behind: st.behind,
                operation: operation(&facts.git_dir),
                linked_worktree: facts.linked,
                submodule: facts.submodule,
                sparse: facts.sparse,
                shallow: facts.shallow,
            },
            stamp: probe.stamp.clone(),
            base,
            counts,
            files,
            total,
            truncated,
        };
        repo.inner
            .lock()
            .unwrap()
            .results
            .insert(key, (probe.stamp.clone(), Arc::new(result.clone())));
        Ok(result)
    }

    // ------------------------------------------------------------------
    // Methods

    pub async fn git_status(
        self: &Arc<Self>,
        p: GitStatusParams,
        _view_only: bool,
    ) -> Result<GitStatusResult, ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        let (root, dir) = self.git_root(&ctx, &p.scope)?;
        let repo = self.git.repo(&dir);
        // One computation per root at a time: a request that waited takes
        // the status run that started after it asked.
        let asked = Instant::now();
        let _flight = repo.flight.lock().await;
        let comparison = p.comparison.unwrap_or(Comparison::Uncommitted);
        self.git_blocking(move |s| s.status_blocking(root, &dir, comparison, p.base, asked))
            .await
    }

    pub async fn git_diff(
        self: &Arc<Self>,
        p: GitDiffParams,
        view_only: bool,
    ) -> Result<GitDiffResult, ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        self.git_blocking(move |s| s.diff_blocking(&ctx, p, view_only))
            .await
    }

    fn diff_blocking(
        &self,
        ctx: &Ctx,
        p: GitDiffParams,
        view_only: bool,
    ) -> Result<GitDiffResult, ApiError> {
        let (root, dir) = self.git_root(ctx, &p.scope)?;
        let r = self.resolve_scope(ctx, &p.scope)?;
        let t = self.target(ctx, &r, &p.path, view_only)?;
        if t.wire.is_empty() {
            return Err(outside_root(&p.path));
        }
        let old = match &p.old_path {
            Some(o) => Some(self.target(ctx, &r, o, view_only)?.wire),
            None => None,
        };
        let facts = self.facts(&dir)?;
        let head = self.rev_commit(&dir, "HEAD")?;
        let merge_base = match (&p.section, &p.merge_base) {
            (Section::Branch, Some(mb)) => {
                if !valid_rev(mb) {
                    return Err(not_found_rev(mb));
                }
                Some(
                    self.rev_commit(&dir, mb)?
                        .ok_or_else(|| not_found_rev(mb))?,
                )
            }
            (Section::Branch, None) => {
                let probe = self.fresh_probe(&dir, &facts, None)?;
                let b = self.base(&dir, &probe, None)?;
                Some(b.merge_base.ok_or_else(|| {
                    with(
                        err(
                            ApiErrorCode::NotFound,
                            "there is no merge base to compare with",
                            Retry::Never,
                        ),
                        "reason",
                        json!(b.unavailable),
                    )
                })?)
            }
            _ => None,
        };
        // Cache key: HEAD, the index file's stat, the file's stat(s).
        let st = |w: &str| {
            std::fs::symlink_metadata(dir.join(w))
                .map(|m| stat_key(&m))
                .unwrap_or_default()
        };
        let index = std::fs::metadata(facts.git_dir.join("index"))
            .map(|m| stat_key(&m))
            .unwrap_or_default();
        let key = format!(
            "{}\0{:?}\0{}\0{}\0{}\0{:?}\0{}\0{:?}\0{:?}",
            dir.display(),
            head,
            index,
            t.wire,
            st(&t.wire),
            old,
            old.as_deref().map(st).unwrap_or_default(),
            p.section,
            merge_base
        );
        if let Some(r) = self.git.patches.lock().unwrap().0.get(&key) {
            return Ok((**r).clone());
        }
        let common = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        let mut a = args(common);
        let mut paths: Vec<String> = old.iter().cloned().collect();
        paths.push(t.wire.clone());
        let untracked = |s: &FileService| -> Result<Vec<OsString>, ApiError> {
            // A file git does not track: diff it against nothing (only
            // regular files and symlinks inside the root).
            s.canonical(&r, &t, false)?;
            let m = std::fs::symlink_metadata(&t.path).map_err(|e| io_error(&e, &t.wire, false))?;
            if !(m.is_file() || m.is_symlink()) {
                return Err(err(
                    ApiErrorCode::NotRegularFile,
                    format!("{} is not a regular file", t.wire),
                    Retry::Never,
                ));
            }
            let mut a = args(common);
            a.extend(args(["--no-index", "--", "/dev/null", t.wire.as_str()]));
            Ok(a)
        };
        match p.section {
            Section::Staged => a.extend(args(["--cached", "-M"])),
            Section::Unstaged => {}
            Section::Conflicted => a.push("HEAD".into()),
            Section::Untracked => a = untracked(self)?,
            Section::Branch => {
                a.extend(args(["-M", merge_base.as_deref().expect("set above")]));
            }
            Section::Unknown(_) => {
                return Err(err(
                    ApiErrorCode::Unknown("invalid_params".into()),
                    "unknown section",
                    Retry::Never,
                ))
            }
        }
        if p.section != Section::Untracked {
            a.push("--".into());
            a.extend(paths.iter().map(OsString::from));
        }
        let program = self.git.program.lock().unwrap().clone();
        let mut o = run_git(
            &program,
            &dir,
            &a,
            QUERY_TIMEOUT,
            PATCH_MAX_BYTES as usize + 1,
            LIST_OUTPUT_MAX,
        )?;
        let no_index = p.section == Section::Untracked;
        if o.code != Some(0) && !(no_index && o.code == Some(1)) {
            return Err(exit_error(&o, "diff"));
        }
        // An untracked file in the branch comparison: git diff has nothing.
        if p.section == Section::Branch
            && o.total == 0
            && std::fs::symlink_metadata(&t.path).is_ok()
        {
            let ls = self.git(
                &dir,
                args(["ls-files", "-z", "--", t.wire.as_str()]),
                QUERY_TIMEOUT,
                4096,
            )?;
            if ls.stdout.is_empty() {
                let a = untracked(self)?;
                o = run_git(
                    &program,
                    &dir,
                    &a,
                    QUERY_TIMEOUT,
                    PATCH_MAX_BYTES as usize + 1,
                    LIST_OUTPUT_MAX,
                )?;
            }
        }
        let mut bytes = o.stdout;
        let truncated = o.truncated || bytes.len() as u64 > PATCH_MAX_BYTES;
        if truncated {
            bytes.truncate(PATCH_MAX_BYTES as usize);
            if let Some(nl) = bytes.iter().rposition(|c| *c == b'\n') {
                bytes.truncate(nl + 1);
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        let replaced = matches!(text, std::borrow::Cow::Owned(_));
        let patch = text.into_owned();
        let binary = !patch.contains("\n@@")
            && patch
                .lines()
                .any(|l| l.starts_with("Binary files ") || l == "GIT binary patch");
        let result = GitDiffResult {
            root,
            path: t.wire.clone(),
            section: p.section,
            head,
            patch,
            size: o.total,
            truncated,
            binary,
            replaced,
        };
        let mut c = self.git.patches.lock().unwrap();
        c.0.insert(key.clone(), Arc::new(result.clone()));
        c.1.push_back(key);
        while c.1.len() > 64 {
            if let Some(k) = c.1.pop_front() {
                c.0.remove(&k);
            }
        }
        Ok(result)
    }

    /// `files.read` of a Git version (`index`, `head`, `merge_base`,
    /// `commit`): the blob, chunked and decoded like a file.
    pub(crate) fn read_version_blocking(
        &self,
        ctx: &Ctx,
        p: &FilesReadParams,
        view_only: bool,
    ) -> Result<FilesReadResult, ApiError> {
        let version = p.version.clone().unwrap_or_default();
        let (root, dir) = self.git_root(ctx, &p.scope)?;
        let r = self.resolve_scope(ctx, &p.scope)?;
        let t = self.target(ctx, &r, &p.path, view_only)?;
        let seen = p.revision.is_some();
        let facts = self.facts(&dir)?;
        let full = format!("{}{}", facts.prefix, t.wire);
        let missing = |what: &str, reason: Option<&str>| {
            let code = if seen {
                ApiErrorCode::Deleted
            } else {
                ApiErrorCode::NotFound
            };
            let mut e = with(
                err(code, format!("{} is not in {what}", t.wire), Retry::Never),
                "path",
                json!(t.wire),
            );
            if let Some(r) = reason {
                e = with(e, "reason", json!(r));
            }
            e
        };
        let (commit, blob) = match &version {
            FileVersion::Worktree => unreachable!("plain reads do not come here"),
            FileVersion::Index => {
                let o = self.git(
                    &dir,
                    args(["ls-files", "-s", "-z", "--full-name", "--", t.wire.as_str()]),
                    QUERY_TIMEOUT,
                    1024 * 1024,
                )?;
                if o.code != Some(0) {
                    return Err(exit_error(&o, "ls-files"));
                }
                let mut stage0 = None;
                let mut unmerged = false;
                for rec in tokens(&o.stdout, o.truncated) {
                    let Some(tab) = rec.iter().position(|c| *c == b'\t') else {
                        continue;
                    };
                    if &rec[tab + 1..] != full.as_bytes() {
                        continue;
                    }
                    let f: Vec<&str> = std::str::from_utf8(&rec[..tab])
                        .unwrap_or("")
                        .split(' ')
                        .collect();
                    if f.len() == 3 {
                        if f[2] == "0" {
                            stage0 = Some((f[0].to_owned(), f[1].to_owned()));
                        } else {
                            unmerged = true;
                        }
                    }
                }
                let Some((mode, oid)) = stage0 else {
                    return Err(missing("the index", unmerged.then_some("unmerged")));
                };
                let size = if mode == "160000" {
                    0
                } else {
                    let o = self.git(
                        &dir,
                        args(["cat-file", "-s", oid.as_str()]),
                        QUERY_TIMEOUT,
                        4096,
                    )?;
                    String::from_utf8_lossy(&o.stdout)
                        .trim()
                        .parse()
                        .unwrap_or(0)
                };
                let kind = if mode == "160000" { "commit" } else { "blob" };
                (
                    None,
                    Blob {
                        mode,
                        oid,
                        kind: kind.into(),
                        size,
                    },
                )
            }
            other => {
                let commit = match other {
                    FileVersion::Head => self
                        .rev_commit(&dir, "HEAD")?
                        .ok_or_else(|| missing("HEAD", Some("unborn")))?,
                    FileVersion::Commit { commit } => {
                        if !valid_rev(commit) {
                            return Err(not_found_rev(commit));
                        }
                        self.rev_commit(&dir, commit)?
                            .ok_or_else(|| not_found_rev(commit))?
                    }
                    FileVersion::MergeBase { base } => {
                        let probe = self.fresh_probe(&dir, &facts, None)?;
                        let b = self.base(&dir, &probe, base.as_deref())?;
                        b.merge_base.ok_or_else(|| {
                            with(
                                err(
                                    ApiErrorCode::NotFound,
                                    "there is no merge base to read from",
                                    Retry::Never,
                                ),
                                "reason",
                                json!(b.unavailable),
                            )
                        })?
                    }
                    _ => unreachable!(),
                };
                let o = self.git(
                    &dir,
                    args([
                        "ls-tree",
                        "-z",
                        "-l",
                        "--full-name",
                        commit.as_str(),
                        "--",
                        t.wire.as_str(),
                    ]),
                    QUERY_TIMEOUT,
                    1024 * 1024,
                )?;
                if o.code != Some(0) {
                    return Err(exit_error(&o, "ls-tree"));
                }
                let mut found = None;
                for rec in tokens(&o.stdout, o.truncated) {
                    let Some(tab) = rec.iter().position(|c| *c == b'\t') else {
                        continue;
                    };
                    if &rec[tab + 1..] != full.as_bytes() {
                        continue;
                    }
                    let h = String::from_utf8_lossy(&rec[..tab]).into_owned();
                    let f: Vec<&str> = h.split_whitespace().collect();
                    if f.len() == 4 {
                        found = Some(Blob {
                            mode: f[0].to_owned(),
                            kind: f[1].to_owned(),
                            oid: f[2].to_owned(),
                            size: f[3].parse().unwrap_or(0),
                        });
                    }
                }
                let what = format!("commit {}", &commit[..commit.len().min(12)]);
                let blob = found.ok_or_else(|| missing(&what, None))?;
                (Some(commit), blob)
            }
        };
        if blob.kind != "blob" {
            let kind = if blob.mode == "160000" || blob.kind == "commit" {
                "submodule"
            } else {
                "dir"
            };
            return Err(with(
                err(
                    ApiErrorCode::NotRegularFile,
                    format!("{} is a {kind} in that version", t.wire),
                    Retry::Never,
                ),
                "kind",
                json!(kind),
            ));
        }
        let rev = format!("git:{}", blob.oid);
        if let Some(want) = &p.revision {
            if want != &rev {
                return Err(with(
                    err(
                        ApiErrorCode::RevisionConflict,
                        format!("{} changed", t.wire),
                        Retry::AfterResync,
                    ),
                    "revision",
                    json!(rev),
                ));
            }
        }
        let size = blob.size;
        let bytes = if size > VIEW_MAX_BYTES {
            // Only the head, to tell binary from too large.
            let o = self.git(
                &dir,
                args(["cat-file", "blob", blob.oid.as_str()]),
                QUERY_TIMEOUT,
                SNIFF_BYTES,
            )?;
            Arc::new(o.stdout)
        } else {
            self.blob(&dir, &blob.oid)?
        };
        let kind = sniff(&bytes[..bytes.len().min(SNIFF_BYTES)]);
        // A version is never streamed: audio or video in Git is binary.
        if let Sniffed::Binary | Sniffed::Media(_) = kind {
            return Err(with(
                err(
                    ApiErrorCode::Binary,
                    format!("{} is a binary file", t.wire),
                    Retry::Never,
                ),
                "size",
                json!(size),
            ));
        }
        if size > VIEW_MAX_BYTES {
            return Err(with(
                with(
                    err(
                        ApiErrorCode::TooLarge,
                        format!("{} is larger than {VIEW_MAX_BYTES} bytes", t.wire),
                        Retry::Never,
                    ),
                    "size",
                    json!(size),
                ),
                "limit",
                json!(VIEW_MAX_BYTES),
            ));
        }
        let mut out = FilesReadResult {
            root,
            path: t.wire.clone(),
            kind: ReadKind::Text,
            encoding: None,
            mime: text_mime(kind, &bytes[..bytes.len().min(SNIFF_BYTES)]),
            size: bytes.len() as u64,
            mtime_ms: None,
            revision: rev,
            offset: p.offset,
            next_offset: p.offset,
            eof: p.offset >= bytes.len() as u64,
            text: None,
            replaced: false,
            data_base64: None,
            version: Some(version),
            commit,
            width: None,
            height: None,
        };
        fill_chunk(&mut out, kind, p.max_bytes, &|buf, at| {
            let at = (at as usize).min(bytes.len());
            let n = buf.len().min(bytes.len() - at);
            buf[..n].copy_from_slice(&bytes[at..at + n]);
            Ok(n)
        })
        .map_err(|e| io_error(&e, &t.wire, seen))?;
        Ok(out)
    }

    /// A blob's bytes (at most [`VIEW_MAX_BYTES`]), cached by object id.
    fn blob(&self, dir: &Path, oid: &str) -> Result<Arc<Vec<u8>>, ApiError> {
        if let Some(b) = self.git.blobs.lock().unwrap().0.get(oid) {
            return Ok(b.clone());
        }
        let o = self.git(
            dir,
            args(["cat-file", "blob", oid]),
            QUERY_TIMEOUT,
            VIEW_MAX_BYTES as usize + 1,
        )?;
        if o.code != Some(0) {
            return Err(exit_error(&o, "cat-file"));
        }
        let b = Arc::new(o.stdout);
        let mut c = self.git.blobs.lock().unwrap();
        c.0.insert(oid.to_owned(), b.clone());
        c.1.push_back(oid.to_owned());
        c.2 += b.len();
        while c.2 > BLOB_CACHE_BYTES {
            let Some(k) = c.1.pop_front() else { break };
            if let Some(old) = c.0.remove(&k) {
                c.2 -= old.len();
            }
        }
        Ok(b)
    }

    // ------------------------------------------------------------------
    // Watch

    /// `git.watch`: the stamp now and a queue for `git.changed`.
    pub async fn git_watch(
        self: &Arc<Self>,
        p: GitWatchParams,
        _view_only: bool,
        conn: Arc<Notify>,
    ) -> Result<(GitWatchResult, Arc<WatchQueue>), ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        let (root, dir) = self.git_root(&ctx, &p.scope)?;
        let d = dir.clone();
        let probe = self
            .git_blocking(move |s| {
                let facts = s.facts(&d)?;
                s.fresh_probe(&d, &facts, None)
            })
            .await?;
        let watch_id = {
            let mut n = self.git.next_watch.lock().unwrap();
            *n += 1;
            WatchId::from(format!("gw{n}"))
        };
        let cache_epoch = self.engine.cache_epoch().to_owned();
        let q = Arc::new(WatchQueue::new(
            watch_id.clone(),
            cache_epoch.clone(),
            self.engine.config().watch_queue_bytes,
            conn,
        ));
        self.git.watches.lock().unwrap().push(Watch {
            queue: q.clone(),
            scope: p.scope,
            root: root.clone(),
            dir,
            last: probe.stamp.clone(),
        });
        self.start_git_poller();
        Ok((
            GitWatchResult {
                watch_id,
                cache_epoch,
                seq: 0.into(),
                root,
                stamp: probe.stamp,
                head: probe.status.head.clone(),
            },
            q,
        ))
    }

    fn start_git_poller(self: &Arc<Self>) {
        let mut running = self.git.poller.lock().unwrap();
        if *running {
            return;
        }
        *running = true;
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let every = match weak.upgrade() {
                    Some(s) => *s.git.poll.lock().unwrap(),
                    None => return,
                };
                tokio::time::sleep(every).await;
                let Some(s) = weak.upgrade() else { return };
                if !s.git_poll_once(every).await {
                    return;
                }
            }
        });
    }

    /// One round: each watched repository that is due is probed once; a
    /// changed stamp is pushed to its watches. False when no watch is left.
    async fn git_poll_once(self: &Arc<Self>, every: Duration) -> bool {
        let todo: Vec<(FileScope, PathBuf)> = {
            let mut ws = self.git.watches.lock().unwrap();
            ws.retain(|w| !w.queue.is_closed());
            if ws.is_empty() {
                *self.git.poller.lock().unwrap() = false;
                return false;
            }
            let mut seen = HashSet::new();
            ws.iter()
                .filter(|w| seen.insert(w.dir.clone()))
                .map(|w| (w.scope.clone(), w.dir.clone()))
                .collect()
        };
        for (scope, dir) in todo {
            // The root may have moved (workspace switch) or gone.
            let check = self
                .ctx(Some(&scope), None, None)
                .and_then(|ctx| self.git_root(&ctx, &scope));
            let close = match check {
                Ok((_, d)) if d == dir => None,
                Ok(_) => Some("root_moved".to_owned()),
                Err(e) => Some(e.code.as_str().to_owned()),
            };
            if let Some(reason) = close {
                for w in self.git.watches.lock().unwrap().iter() {
                    if w.dir == dir && w.scope == scope {
                        w.queue.close_with_reason(&reason);
                    }
                }
                continue;
            }
            let repo = self.git.repo(&dir);
            let due = {
                let inner = repo.inner.lock().unwrap();
                match &inner.probe {
                    Some(p) => {
                        let wait = (p.took * 10)
                            .max(every)
                            .min(Duration::from_millis(GIT_POLL_MAX_MS));
                        p.at.elapsed() + Duration::from_millis(50) >= wait
                    }
                    None => true,
                }
            };
            if !due {
                continue;
            }
            let Ok(_flight) = repo.flight.try_lock() else {
                // A status request is computing: its probe serves next round.
                continue;
            };
            let d = dir.clone();
            let probe = self
                .git_blocking(move |s| {
                    let facts = s.facts(&d)?;
                    let p = s.probe(&d, &facts)?;
                    s.git.repo(&d).inner.lock().unwrap().probe = Some(p.clone());
                    Ok(p)
                })
                .await;
            let probe = match probe {
                Ok(p) => p,
                Err(e) if e.code == ApiErrorCode::NotARepository => {
                    for w in self.git.watches.lock().unwrap().iter() {
                        if w.dir == dir {
                            w.queue.close_with_reason("not_a_repository");
                        }
                    }
                    continue;
                }
                Err(_) => continue,
            };
            let mut ws = self.git.watches.lock().unwrap();
            for w in ws.iter_mut().filter(|w| w.dir == dir) {
                if w.last != probe.stamp {
                    w.last = probe.stamp.clone();
                    let data = GitChanged {
                        root: w.root.clone(),
                        stamp: probe.stamp.clone(),
                        head: probe.status.head.clone(),
                    };
                    let raw: Arc<RawValue> = Arc::from(
                        RawValue::from_string(serde_json::to_string(&data).expect("serializes"))
                            .expect("valid JSON"),
                    );
                    w.queue.push(GIT_CHANGED, &raw);
                }
            }
        }
        true
    }
}

fn not_found_rev(rev: &str) -> ApiError {
    with(
        with(
            err(
                ApiErrorCode::NotFound,
                format!("{rev} does not name a commit"),
                Retry::Never,
            ),
            "reason",
            json!("unknown_commit"),
        ),
        "commit",
        json!(rev),
    )
}

fn config_key(git_dir: &Path, common: &Path) -> String {
    [common.join("config"), git_dir.join("config.worktree")]
        .iter()
        .map(|p| {
            std::fs::metadata(p)
                .map(|m| stat_key(&m))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The operation in progress, from the files in the (per work tree) git dir.
fn operation(git_dir: &Path) -> Option<Operation> {
    let has = |p: &str| git_dir.join(p).exists();
    if has("rebase-merge") {
        Some(Operation::Rebase)
    } else if has("rebase-apply") {
        Some(if has("rebase-apply/applying") {
            Operation::Am
        } else {
            Operation::Rebase
        })
    } else if has("MERGE_HEAD") {
        Some(Operation::Merge)
    } else if has("CHERRY_PICK_HEAD") {
        Some(Operation::CherryPick)
    } else if has("REVERT_HEAD") {
        Some(Operation::Revert)
    } else if has("BISECT_LOG") {
        Some(Operation::Bisect)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
