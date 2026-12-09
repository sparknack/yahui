//! One core session: connects the way herdr-app does (framed mode, one
//! connection for calls, the event stream and attach streams; herdr-app
//! `src/hc.rs` `Core::connect`/`subscribe`), keeps the local terminals and
//! the `herdr-app` document current, and reconnects when the line drops or
//! goes quiet. A core restart keeps terminal ids; it is told apart from a
//! dropped line by the core's pid (`server.status`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hc_client::client::Client;
use hc_client::events::Notification;
use hc_client::{Error as HcError, wire};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

use crate::arrange::{self, Arrangement, Context};
use crate::document::{self, DocSnapshot};
use crate::repo::{self, RepoInfo};
use crate::terminals::{Store, Terminals, live_cwd};

pub const DOC_NAME: &str = herdr_app_doc::DOC_NAME;

#[derive(Clone, Debug)]
pub struct Config {
    /// The core's socket; `None`: found as herdr-core finds it ([`crate::paths`]).
    pub socket: Option<PathBuf>,
    /// This user's home (unnamed workspaces in it are called `~`).
    pub home: PathBuf,
    /// Where `worktree.create` puts new worktrees; `None`: herdr-app's setting
    /// or its default `~/.herdr/worktrees` ([`repo::default_worktree_root`]).
    pub worktree_root: Option<PathBuf>,
    /// No event and no heartbeat for this long: the line is dead, reconnect.
    /// The core sends a heartbeat every 15 s when idle.
    pub quiet_timeout: Duration,
    /// How long one API call may take.
    pub call_timeout: Duration,
    /// First delay between reconnect attempts (doubles up to 5 s).
    pub reconnect_delay: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            socket: None,
            home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into()),
            worktree_root: None,
            quiet_timeout: Duration::from_secs(40),
            call_timeout: Duration::from_secs(30),
            reconnect_delay: Duration::from_millis(100),
        }
    }
}

/// Which core this is: `id` survives restarts, `pid` does not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreIdentity {
    pub id: String,
    pub name: String,
    pub version: String,
    pub pid: u32,
}

/// Everything this backend knows, as of `revision`.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub revision: u64,
    pub connected: bool,
    pub core: Option<CoreIdentity>,
    /// Times a new core process was found after a reconnect.
    pub restarts: u64,
    /// Times the session was established (1 after the first connect).
    pub sessions: u64,
    pub terminals: Terminals,
    pub seq: u64,
    pub document: DocSnapshot,
    pub repos: HashMap<String, Option<RepoInfo>>,
    pub hello_features: Vec<String>,
}

#[derive(Debug)]
pub enum ConnectError {
    Socket(String),
    Io(std::io::Error),
    Core(HcError),
    Timeout(&'static str),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::Socket(s) => write!(f, "socket: {s}"),
            ConnectError::Io(e) => write!(f, "cannot reach the core: {e}"),
            ConnectError::Core(e) => write!(f, "core: {e}"),
            ConnectError::Timeout(what) => write!(f, "core did not answer {what}"),
        }
    }
}

impl std::error::Error for ConnectError {}

pub(crate) struct Inner {
    pub(crate) config: Config,
    socket: PathBuf,
    client: Mutex<Option<Arc<Client>>>,
    state: Mutex<Snapshot>,
    changes: watch::Sender<u64>,
    stop: Notify,
    stopped: std::sync::atomic::AtomicBool,
    repo_asking: Mutex<HashSet<String>>,
    /// One structural write at a time (they would only conflict with each other).
    pub(crate) write_lock: tokio::sync::Mutex<()>,
    pub(crate) write_hook: Mutex<Option<WriteHook>>,
}

/// Runs between a write's `doc.get` and its `doc.set` (attempt 0, then 1).
pub type WriteHook = Arc<dyn Fn(u32) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;

/// A herdr-core backend: a peer herdr-app instance on this machine's core.
#[derive(Clone)]
pub struct Backend {
    pub(crate) inner: Arc<Inner>,
}

struct Session {
    client: Arc<Client>,
    events: hc_client::Stream,
}

impl Backend {
    /// Connects (the first connection must succeed), then keeps the session
    /// alive in the background until [`Backend::shutdown`].
    pub async fn connect(config: Config) -> Result<Backend, ConnectError> {
        let socket = match &config.socket {
            Some(s) => s.clone(),
            None => crate::paths::socket_path(&crate::paths::ProcessEnv).map_err(ConnectError::Socket)?,
        };
        let (changes, _) = watch::channel(0);
        let inner = Arc::new(Inner {
            config,
            socket,
            client: Mutex::new(None),
            state: Mutex::new(Snapshot::default()),
            changes,
            stop: Notify::new(),
            stopped: false.into(),
            repo_asking: Mutex::default(),
            write_lock: tokio::sync::Mutex::new(()),
            write_hook: Mutex::new(None),
        });
        let session = establish(&inner).await?;
        tokio::spawn(run(inner.clone(), session));
        Ok(Backend { inner })
    }

    pub fn snapshot(&self) -> Snapshot {
        self.inner.state.lock().unwrap().clone()
    }

    /// The arrangement now (see [`crate::arrange`]).
    pub fn arrangement(&self) -> Arrangement {
        let s = self.inner.state.lock().unwrap();
        let cx = Context { home: self.inner.config.home.to_string_lossy().into_owned(), repos: s.repos.clone() };
        arrange::arrange(&s.document.state, &s.terminals, &cx)
    }

    /// Changes to the revision on every change of terminals, document,
    /// repository facts or connection.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }

    /// Waits until `f` holds for the arrangement, or `timeout`.
    pub async fn wait_for<T>(&self, timeout: Duration, mut f: impl FnMut(&Arrangement, &Snapshot) -> Option<T>) -> Option<T> {
        let mut rx = self.changes();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            rx.borrow_and_update();
            if let Some(v) = f(&self.arrangement(), &self.snapshot()) {
                return Some(v);
            }
            match tokio::time::timeout_at(deadline, rx.changed()).await {
                Ok(Ok(())) => {}
                _ => return f(&self.arrangement(), &self.snapshot()),
            }
        }
    }

    /// The runtime epoch: changes when the core process changes.
    pub fn epoch(&self) -> Option<String> {
        self.inner.state.lock().unwrap().core.as_ref().map(|c| format!("{}-{}", c.id, c.pid))
    }

    /// The current connection, or `runtime_offline`.
    pub fn client(&self) -> Result<Arc<Client>, yahui_protocol::ApiError> {
        self.inner.client.lock().unwrap().clone().ok_or_else(crate::error::offline)
    }

    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, yahui_protocol::ApiError> {
        let client = self.client()?;
        match tokio::time::timeout(self.inner.config.call_timeout, client.call_raw(method, params)).await {
            Ok(r) => r.map_err(|e| crate::error::from_core(method, e)),
            Err(_) => Err(crate::error::outcome_unknown(method)),
        }
    }

    pub(crate) fn update(&self, f: impl FnOnce(&mut Snapshot)) {
        update(&self.inner, f);
    }

    /// Stops the background session and closes the connection.
    pub async fn shutdown(&self) {
        self.inner.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.stop.notify_waiters();
        self.inner.stop.notify_one();
        *self.inner.client.lock().unwrap() = None;
        update(&self.inner, |s| s.connected = false);
    }

    /// Test hook: called between reading and writing the document, to let
    /// another writer in.
    #[doc(hidden)]
    pub fn set_write_hook(&self, hook: Option<WriteHook>) {
        *self.inner.write_hook.lock().unwrap() = hook;
    }

    pub(crate) fn home(&self) -> String {
        self.inner.config.home.to_string_lossy().into_owned()
    }

    pub(crate) fn worktree_root(&self) -> PathBuf {
        self.inner.config.worktree_root.clone().unwrap_or_else(|| repo::default_worktree_root(&self.inner.config.home))
    }

    /// Asks git about a folder now (bypassing the cache) and caches the answer.
    pub async fn refresh_repo(&self, folder: &str) -> Option<RepoInfo> {
        let info = repo::repo_info(folder).await.ok().flatten();
        let f = folder.to_owned();
        let i = info.clone();
        self.update(move |s| {
            s.repos.insert(f, i);
        });
        info
    }
}

fn update(inner: &Inner, f: impl FnOnce(&mut Snapshot)) {
    let revision = {
        let mut s = inner.state.lock().unwrap();
        f(&mut s);
        s.revision += 1;
        s.revision
    };
    inner.changes.send_replace(revision);
}

async fn timed<T>(inner: &Inner, what: &'static str, f: impl std::future::Future<Output = Result<T, HcError>>) -> Result<T, ConnectError> {
    match tokio::time::timeout(inner.config.call_timeout, f).await {
        Ok(r) => r.map_err(ConnectError::Core),
        Err(_) => Err(ConnectError::Timeout(what)),
    }
}

/// Connect, `hello`, `events.subscribe` (unfiltered: terminals and every
/// document change), then read the document: schema/README.md "Subscribe
/// before reading".
async fn establish(inner: &Arc<Inner>) -> Result<Session, ConnectError> {
    let stream = tokio::net::UnixStream::connect(&inner.socket).await.map_err(ConnectError::Io)?;
    let (r, w) = stream.into_split();
    let (client, hello) = timed(inner, "hello", Client::framed(r, w)).await?;
    let client = Arc::new(client);
    let status = timed(inner, "server.status", client.call_raw("server.status", json!({}))).await?;
    let core = CoreIdentity {
        id: hello.core.id.clone(),
        name: hello.core.name.clone(),
        version: hello.version.clone(),
        pid: status["pid"].as_u64().unwrap_or(0) as u32,
    };
    let sub = timed(inner, "events.subscribe", client.call_raw("events.subscribe", json!({}))).await?;
    let seq = sub["seq"].as_u64().unwrap_or(0);
    let channel = sub["channel"].as_u64().ok_or(ConnectError::Timeout("events.subscribe: no channel"))? as u32;
    let records: Vec<hc_client::types::Terminal> = serde_json::from_value(sub["terminals"].clone()).unwrap_or_default();
    let events = client.stream(channel);
    let doc = read_document(inner, &client).await?;
    let store = Store::from_snapshot(seq, records);
    *inner.client.lock().unwrap() = Some(client.clone());
    update(inner, |s| {
        if s.core.as_ref().is_some_and(|c| c.pid != core.pid || c.id != core.id) {
            s.restarts += 1;
        }
        s.core = Some(core);
        s.sessions += 1;
        s.connected = true;
        s.seq = store.seq;
        s.terminals = store.terminals;
        s.document = doc;
        s.hello_features = hello.features.clone();
    });
    ask_repos(inner, &HashSet::new());
    Ok(Session { client, events })
}

async fn read_document(inner: &Inner, client: &Client) -> Result<DocSnapshot, ConnectError> {
    let got = timed(inner, "doc.get", client.call_raw("doc.get", json!({"name": DOC_NAME}))).await?;
    Ok(DocSnapshot { state: document::classify(got["value"].clone()), version: got["version"].as_u64().unwrap_or(0) })
}

/// Keeps the session going; reconnects with backoff when it ends.
async fn run(inner: Arc<Inner>, mut session: Session) {
    loop {
        pump(&inner, &mut session).await;
        *inner.client.lock().unwrap() = None;
        if inner.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        update(&inner, |s| s.connected = false);
        let mut delay = inner.config.reconnect_delay;
        session = loop {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = inner.stop.notified() => return,
            }
            if inner.stopped.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            match establish(&inner).await {
                Ok(s) => break s,
                Err(_) => delay = (delay * 2).min(Duration::from_secs(5)),
            }
        };
    }
}

/// Applies the event stream until it ends or goes quiet.
async fn pump(inner: &Arc<Inner>, session: &mut Session) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let frame = tokio::select! {
            f = session.events.recv() => f,
            _ = tokio::time::sleep(inner.config.quiet_timeout) => return,
            _ = inner.stop.notified() => return,
        };
        let Some(frame) = frame else { return };
        if frame.kind == wire::CLOSE {
            return;
        }
        if frame.kind != wire::DATA {
            continue;
        }
        let _ = session.events.credit(frame.payload.len() as u32);
        buf.extend_from_slice(&frame.payload);
        let mut lines = Vec::new();
        while let Some(at) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=at).collect();
            lines.push(line);
        }
        let mut reread = false;
        let mut moved = HashSet::new();
        let mut changed = false;
        {
            let mut s = inner.state.lock().unwrap();
            let mut store = Store { seq: s.seq, terminals: std::mem::take(&mut s.terminals) };
            for line in lines {
                let Ok(note) = serde_json::from_slice::<Notification>(&line) else { continue };
                let applied = store.apply(note, DOC_NAME);
                reread |= applied.document;
                changed |= applied.terminals;
                for a in applied.moved {
                    if let Some(t) = store.terminals.get(&a) {
                        moved.insert(live_cwd(t).to_owned());
                    }
                }
            }
            s.seq = store.seq;
            s.terminals = store.terminals;
        }
        if changed {
            update(inner, |_| {});
        }
        if reread {
            match read_document(inner, &session.client).await {
                Ok(doc) => update(inner, |s| s.document = doc),
                Err(_) => return,
            }
        }
        if changed || reread {
            ask_repos(inner, &moved);
        }
    }
}

/// Asks git about every folder the arrangement needs that is not cached
/// (and again about `stale` ones), in the background.
fn ask_repos(inner: &Arc<Inner>, stale: &HashSet<String>) {
    let wanted: Vec<String> = {
        let s = inner.state.lock().unwrap();
        let mut folders: HashSet<String> = s.terminals.values().map(|t| live_cwd(t).to_owned()).collect();
        if let Some(doc) = s.document.state.document() {
            folders.extend(doc.spaces().iter().filter_map(|sp| sp.folder.clone()));
        }
        folders
            .into_iter()
            .filter(|f| !f.is_empty() && (!s.repos.contains_key(f) || stale.contains(f)))
            .collect()
    };
    for folder in wanted {
        if !inner.repo_asking.lock().unwrap().insert(folder.clone()) {
            continue;
        }
        let inner = inner.clone();
        tokio::spawn(async move {
            let answer = repo::repo_info(&folder).await;
            inner.repo_asking.lock().unwrap().remove(&folder);
            if let Ok(info) = answer {
                let changed = inner.state.lock().unwrap().repos.get(&folder) != Some(&info);
                if changed {
                    update(&inner, |s| {
                        s.repos.insert(folder, info);
                    });
                }
            }
        });
    }
}
