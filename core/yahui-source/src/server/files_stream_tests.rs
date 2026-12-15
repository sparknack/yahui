//! `files.stream` through a source connection: the bytes of a range, the
//! checks before the answer, the window, a cancel, a file that shrinks
//! while it streams, and the streams one connection may hold.

use super::*;
use crate::agent::AgentConfig;
use crate::engine::EngineConfig;
use crate::fake::FakeBackend;
use crate::ids::IdDeriver;
use std::path::{Path, PathBuf};
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use yahui_protocol::command::ManagementCommand;
use yahui_protocol::forward::{ack_frame, decode, eof_frame, reset_frame, FrameKind, ACK_EVERY, WINDOW};
use yahui_protocol::jsonrpc::INVALID_PARAMS;

const WAIT: Duration = Duration::from_secs(10);

/// One connection to the source, speaking JSON and stream frames.
struct Wire {
    rd: ReadHalf<DuplexStream>,
    wr: WriteHalf<DuplexStream>,
    next: u64,
    /// Stream frames read while waiting for something else.
    frames: VecDeque<(FrameKind, u64, Vec<u8>)>,
}

enum Msg {
    Json(Value),
    Frame(FrameKind, u64, Vec<u8>),
}

impl Wire {
    async fn open(source: &Arc<Source>) -> Wire {
        let (a, b) = tokio::io::duplex(1 << 20);
        tokio::spawn(source.clone().serve(b));
        let (rd, wr) = tokio::io::split(a);
        let mut w = Wire {
            rd,
            wr,
            next: 0,
            frames: VecDeque::new(),
        };
        let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "hub", "client": {"platform": "test", "version": "0"}});
        assert!(w.call(None, "session.hello", hello).await.get("result").is_some());
        w
    }

    async fn read(&mut self) -> Msg {
        let mut h = [0u8; 4];
        self.rd.read_exact(&mut h).await.unwrap();
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        self.rd.read_exact(&mut b).await.unwrap();
        match decode(&b) {
            Some(f) => Msg::Frame(f.kind, f.stream_id, f.body.to_vec()),
            None => Msg::Json(serde_json::from_slice(&b).unwrap()),
        }
    }

    /// A request; `permission`: as a hub's caller with that permission.
    async fn call(&mut self, permission: Option<&str>, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = format!("r{}", self.next);
        let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(p) = permission {
            req["caller"] = json!({"client_id": "c1", "permission": p});
        }
        let frame = yahui_protocol::frame::encode_message(&req).unwrap();
        self.wr.write_all(&frame).await.unwrap();
        loop {
            match tokio::time::timeout(WAIT, self.read()).await.expect("an answer") {
                Msg::Json(m) if m["id"] == id.as_str() => return m,
                Msg::Json(_) => {}
                Msg::Frame(k, s, b) => self.frames.push_back((k, s, b)),
            }
        }
    }

    /// Sends a stream frame.
    async fn send(&mut self, payload: &[u8]) {
        let frame = yahui_protocol::frame::encode_frame(payload).unwrap();
        self.wr.write_all(&frame).await.unwrap();
    }

    /// The next frame of stream `id`, if one comes within `within`.
    async fn frame_within(&mut self, id: u64, within: Duration) -> Option<(FrameKind, Vec<u8>)> {
        if let Some(i) = self.frames.iter().position(|f| f.1 == id) {
            let (k, _, b) = self.frames.remove(i).unwrap();
            return Some((k, b));
        }
        let deadline = tokio::time::Instant::now() + within;
        loop {
            match tokio::time::timeout_at(deadline, self.read()).await.ok()? {
                Msg::Frame(k, s, b) if s == id => return Some((k, b)),
                Msg::Frame(k, s, b) => self.frames.push_back((k, s, b)),
                Msg::Json(_) => {}
            }
        }
    }

    async fn frame(&mut self, id: u64) -> (FrameKind, Vec<u8>) {
        self.frame_within(id, WAIT)
            .await
            .unwrap_or_else(|| panic!("no frame of stream {id}"))
    }

    /// `DATA` of stream `id` until `n` bytes came, acknowledging nothing.
    async fn data(&mut self, id: u64, n: usize) -> Vec<u8> {
        let mut got = Vec::new();
        while got.len() < n {
            let (k, b) = self.frame(id).await;
            assert_eq!(k, FrameKind::Data, "after {} bytes", got.len());
            got.extend_from_slice(&b);
        }
        got
    }

    /// Takes stream `id` as a device does: its own `EOF` at once and an
    /// `ACK` every `ACK_EVERY` bytes. The bytes until the source's `EOF`,
    /// or with the reason of a `RESET`.
    async fn take(&mut self, id: u64) -> (Vec<u8>, Option<String>) {
        self.send(&eof_frame(id)).await;
        let (mut got, mut unacked) = (Vec::new(), 0u32);
        loop {
            let (k, b) = self.frame(id).await;
            match k {
                FrameKind::Data => {
                    assert!(b.len() <= yahui_protocol::forward::CHUNK_MAX);
                    got.extend_from_slice(&b);
                    unacked += b.len() as u32;
                    if unacked >= ACK_EVERY {
                        self.send(&ack_frame(id, unacked)).await;
                        unacked = 0;
                    }
                }
                FrameKind::Eof => return (got, None),
                FrameKind::Reset => return (got, Some(String::from_utf8(b).unwrap())),
                FrameKind::Ack => panic!("the source acknowledged on stream {id}"),
            }
        }
    }
}

struct T {
    _dir: tempfile::TempDir,
    source: Arc<Source>,
    root: PathBuf,
    outside: PathBuf,
    ws: yahui_protocol::WorkspaceId,
    term: yahui_protocol::TerminalId,
    /// The bytes of `clip.mp4` in the workspace and outside it.
    clip: Vec<u8>,
}

/// A synthetic MP4: an `ftyp` box, then `n` bytes in all.
fn mp4(n: usize) -> Vec<u8> {
    let mut v = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2\0\0\0\x08free".to_vec();
    v.extend((v.len()..n).map(|i| (i * 31 + i / 997) as u8));
    v
}

async fn setup() -> T {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let root = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let clip = mp4(1_000_003);
    std::fs::write(root.join("clip.mp4"), &clip).unwrap();
    std::fs::write(outside.join("clip.mp4"), &clip).unwrap();
    std::fs::write(root.join("a.txt"), "hello\n").unwrap();
    std::fs::write(root.join("p.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    std::fs::write(root.join("x.bin"), b"\x7fELF\0\0\x01").unwrap();
    let fb = Arc::new(FakeBackend::open(None).unwrap());
    let engine = Engine::new(
        Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
        fb.clone(),
        "c_test".into(),
        EngineConfig {
            min_refresh_interval: Duration::ZERO,
            watch_queue_bytes: 1 << 20,
            home: Some(base.to_string_lossy().into_owned()),
        },
    );
    let cmd = ManagementCommand::parse("workspace.create", &json!({"folder": root.to_str().unwrap()}))
        .unwrap()
        .unwrap();
    fb.external("main", &cmd).unwrap();
    engine.refresh_all().await;
    let snap = engine.snapshot();
    let ws = snap.workspaces.iter().find(|w| w.label == "ws").unwrap().id.clone();
    let term = snap
        .terminals
        .iter()
        .find(|t| t.cwd.as_deref() == root.to_str())
        .unwrap()
        .id
        .clone();
    let jdir = base.join("journal");
    crate::store::ensure_private_dir(&jdir).unwrap();
    let journal = Arc::new(Journal::open(&jdir).unwrap());
    // Agents read only under the test directory.
    let agent = AgentConfig {
        env: Some(yahui_agents::binding::Env::from_home(&base)),
        ..AgentConfig::default()
    };
    let source = Source::new(engine, journal, None, SourceConfig { agent, ..SourceConfig::default() });
    T {
        _dir: dir,
        source,
        root,
        outside,
        ws,
        term,
        clip,
    }
}

impl T {
    fn scope(&self) -> Value {
        json!({"kind": "workspace", "workspace_id": self.ws})
    }

    fn link(&self) -> Value {
        json!({"kind": "link", "terminal_id": self.term})
    }
}

fn stream(scope: &Value, path: &str, rev: &str, offset: u64, length: Option<u64>, id: u64) -> Value {
    let mut p = json!({"machine_id": "m_t", "scope": scope, "path": path, "revision": rev, "offset": offset, "stream_id": id});
    if let Some(l) = length {
        p["length"] = json!(l);
    }
    p
}

/// The revision `files.read` gives, as a device reads it before streaming.
async fn read_revision(w: &mut Wire, scope: &Value, path: &str) -> String {
    let r = w
        .call(None, "files.read", json!({"machine_id": "m_t", "scope": scope, "path": path, "offset": 0}))
        .await;
    assert_eq!(r["result"]["kind"], "media", "{r}");
    r["result"]["revision"].as_str().unwrap().to_owned()
}

async fn stat_revision(w: &mut Wire, scope: &Value, path: &str) -> String {
    let r = w
        .call(None, "files.stat", json!({"machine_id": "m_t", "scope": scope, "path": path}))
        .await;
    r["result"]["revision"].as_str().unwrap_or_else(|| panic!("{r}")).to_owned()
}

fn code(m: &Value) -> &str {
    m["error"]["data"]["code"].as_str().unwrap_or_else(|| panic!("not a refusal: {m}"))
}

/// Descriptors of this process open on `path`.
fn open_on(path: &Path) -> usize {
    let fds: Vec<i32> = std::fs::read_dir("/dev/fd")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    fds.into_iter().filter(|&fd| fd_path(fd).as_deref() == Some(path)).count()
}

#[cfg(target_os = "macos")]
fn fd_path(fd: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes into `buf`.
    if unsafe { libc::fcntl(fd, libc::F_GETPATH, buf.as_mut_ptr()) } == -1 {
        return None;
    }
    let n = buf.iter().position(|&b| b == 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..n])))
}

#[cfg(not(target_os = "macos"))]
fn fd_path(fd: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{fd}")).ok()
}

/// Waits until nothing of this process holds `path` open.
async fn closed(path: &Path) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while open_on(path) > 0 {
        assert!(tokio::time::Instant::now() < deadline, "{} is still open", path.display());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ranges_of_a_video_arrive_as_its_bytes() {
    let t = setup().await;
    let mut w = Wire::open(&t.source).await;
    let size = t.clip.len() as u64;
    let rev = read_revision(&mut w, &t.scope(), "clip.mp4").await;

    // A range, with its answer.
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 100_000, Some(300_000), 7)).await;
    let a = &r["result"];
    assert_eq!(a["stream_id"], 7, "{r}");
    assert_eq!((a["mime"].as_str(), a["size"].as_u64(), a["revision"].as_str()), (Some("video/mp4"), Some(size), Some(rev.as_str())));
    assert_eq!((a["offset"].as_u64(), a["length"].as_u64()), (Some(100_000), Some(300_000)));
    assert_eq!((a["path"].as_str(), a["root"]["dir"].as_str()), (Some("clip.mp4"), t.root.to_str()));
    let (got, reset) = w.take(7).await;
    assert_eq!(reset, None);
    assert!(got == t.clip[100_000..400_000], "{} bytes", got.len());

    // From an offset to the end.
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 65_536, None, 8)).await;
    assert_eq!(r["result"]["length"].as_u64(), Some(size - 65_536), "{r}");
    let (got, reset) = w.take(8).await;
    assert_eq!(reset, None);
    assert!(got == t.clip[65_536..], "{} bytes", got.len());

    // A length past the end is clamped; at the end: nothing, then EOF.
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, size - 10, Some(1000), 9)).await;
    assert_eq!(r["result"]["length"].as_u64(), Some(10), "{r}");
    assert!(w.take(9).await == (t.clip[t.clip.len() - 10..].to_vec(), None));
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, size, None, 10)).await;
    assert_eq!(r["result"]["length"].as_u64(), Some(0), "{r}");
    assert_eq!(w.frame(10).await, (FrameKind::Eof, Vec::new()));

    // Every stream ended; the file is closed again.
    closed(&t.root.join("clip.mp4")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_checks_come_before_the_answer() {
    let t = setup().await;
    let mut w = Wire::open(&t.source).await;
    let size = t.clip.len() as u64;
    let rev = read_revision(&mut w, &t.scope(), "clip.mp4").await;

    // Only audio or video.
    for (path, kind) in [("a.txt", "text"), ("p.png", "image"), ("x.bin", "binary")] {
        let r = stat_revision(&mut w, &t.scope(), path).await;
        let e = w.call(None, "files.stream", stream(&t.scope(), path, &r, 0, None, 1)).await;
        assert_eq!(code(&e), "not_media", "{path}: {e}");
        assert_eq!(e["error"]["data"]["details"]["kind"], kind, "{e}");
    }
    // The offset lies in the file.
    let e = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, size + 1, None, 1)).await;
    assert_eq!(code(&e), "invalid_params", "{e}");
    assert_eq!(e["error"]["data"]["details"]["size"].as_u64(), Some(size));
    // A stream id in use.
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, size, None, 2)).await;
    assert!(r.get("result").is_some(), "{r}");
    let e = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 0, None, 2)).await;
    assert_eq!(e["error"]["code"], INVALID_PARAMS, "{e}");
    assert!(w.take(2).await == (Vec::new(), None));

    // The reach of a read device: inside a workspace root (in its scope or
    // as a link), never outside every root.
    let outside = t.outside.join("clip.mp4");
    let out_rev = stat_revision(&mut w, &t.link(), outside.to_str().unwrap()).await;
    let e = w.call(Some("read"), "files.stream", stream(&t.link(), outside.to_str().unwrap(), &out_rev, 0, None, 3)).await;
    assert_eq!(code(&e), "forbidden", "{e}");
    assert_eq!(e["error"]["data"]["details"]["reason"], "outside_root");
    let r = w.call(Some("control"), "files.stream", stream(&t.link(), outside.to_str().unwrap(), &out_rev, 0, Some(10), 3)).await;
    assert_eq!(r["result"]["length"], 10, "{r}");
    assert!(w.take(3).await == (t.clip[..10].to_vec(), None));
    let inside = t.root.join("clip.mp4");
    for (n, scope, path) in [(4, t.scope(), "clip.mp4"), (5, t.link(), inside.to_str().unwrap())] {
        let r = w.call(Some("read"), "files.stream", stream(&scope, path, &rev, 1000, Some(10), n)).await;
        assert_eq!(r["result"]["length"], 10, "{r}");
        assert!(w.take(n).await == (t.clip[1000..1010].to_vec(), None));
    }
    // Traversal stays refused.
    let e = w.call(None, "files.stream", stream(&t.scope(), "../outside/clip.mp4", &out_rev, 0, None, 6)).await;
    assert_eq!(code(&e), "outside_root", "{e}");

    // The file changed since it was read; or it is gone.
    std::fs::write(t.root.join("clip.mp4"), mp4(1_000_004)).unwrap();
    let e = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 0, None, 6)).await;
    assert_eq!(code(&e), "revision_conflict", "{e}");
    let now = stat_revision(&mut w, &t.scope(), "clip.mp4").await;
    assert_eq!(e["error"]["data"]["details"]["revision"], now.as_str());
    std::fs::remove_file(t.root.join("clip.mp4")).unwrap();
    let e = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &now, 0, None, 6)).await;
    assert_eq!(code(&e), "deleted", "{e}");
}

/// The source reads only while the window has room; a device's `RESET`
/// ends the stream and closes the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_waits_for_acknowledgements_and_ends_on_a_reset() {
    let t = setup().await;
    let mut w = Wire::open(&t.source).await;
    let rev = read_revision(&mut w, &t.scope(), "clip.mp4").await;
    let path = t.root.join("clip.mp4");
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 0, None, 1)).await;
    assert!(r.get("result").is_some(), "{r}");
    let window = WINDOW as usize;
    let got = w.data(1, window).await;
    assert!(got == t.clip[..window], "{} bytes", got.len());
    assert_eq!(w.frame_within(1, Duration::from_millis(300)).await, None, "nothing past the window");
    assert_eq!(open_on(&path), 1, "the stream holds the file open");
    w.send(&ack_frame(1, ACK_EVERY)).await;
    let more = w.data(1, ACK_EVERY as usize).await;
    assert!(more == t.clip[window..window + ACK_EVERY as usize]);
    assert_eq!(w.frame_within(1, Duration::from_millis(300)).await, None, "nothing past the window");
    w.send(&reset_frame(1, "closed")).await;
    closed(&path).await;
    w.send(&ack_frame(1, WINDOW)).await;
    assert_eq!(w.frame_within(1, Duration::from_millis(300)).await, None, "the stream is gone");
}

/// A file that ends before its range (it shrank) resets the stream with
/// `changed`; the next stream at the old revision is a conflict.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_shrinks_resets_its_stream_with_changed() {
    let t = setup().await;
    let mut w = Wire::open(&t.source).await;
    let rev = read_revision(&mut w, &t.scope(), "clip.mp4").await;
    let path = t.root.join("clip.mp4");
    let r = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 0, None, 1)).await;
    assert_eq!(r["result"]["length"].as_u64(), Some(t.clip.len() as u64), "{r}");
    w.data(1, WINDOW as usize).await;
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(100_000).unwrap();
    w.send(&ack_frame(1, WINDOW)).await;
    assert_eq!(w.frame(1).await, (FrameKind::Reset, b"changed".to_vec()));
    closed(&path).await;
    let e = w.call(None, "files.stream", stream(&t.scope(), "clip.mp4", &rev, 0, None, 2)).await;
    assert_eq!(code(&e), "revision_conflict", "{e}");
}

/// At most `FILE_STREAMS_MAX` streams on one connection; one that ends
/// gives its place back; another connection has its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_holds_at_most_file_streams_max() {
    let t = setup().await;
    let mut w = Wire::open(&t.source).await;
    let size = t.clip.len() as u64;
    let rev = read_revision(&mut w, &t.scope(), "clip.mp4").await;
    // Streams at the end of the file: EOF at once, open until the device's
    // own EOF.
    let open = |id: u64| stream(&t.scope(), "clip.mp4", &rev, size, None, id);
    for id in 1..=FILE_STREAMS_MAX as u64 {
        let r = w.call(Some("read"), "files.stream", open(id)).await;
        assert!(r.get("result").is_some(), "{id}: {r}");
    }
    let e = w.call(Some("read"), "files.stream", open(100)).await;
    assert_eq!(code(&e), "resource_limit", "{e}");
    assert_eq!(e["error"]["data"]["details"]["max_streams"], FILE_STREAMS_MAX);
    let mut other = Wire::open(&t.source).await;
    let r = other.call(Some("read"), "files.stream", open(100)).await;
    assert!(r.get("result").is_some(), "{r}");
    assert!(other.take(100).await == (Vec::new(), None));
    // One ends (the device's EOF), one is cancelled: two places again.
    assert!(w.take(1).await == (Vec::new(), None));
    w.send(&reset_frame(2, "closed")).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    for id in [100, 101] {
        loop {
            let r = w.call(Some("read"), "files.stream", open(id)).await;
            if r.get("result").is_some() {
                break;
            }
            assert_eq!(code(&r), "resource_limit", "{r}");
            assert!(tokio::time::Instant::now() < deadline, "no place came free");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let e = w.call(Some("read"), "files.stream", open(102)).await;
    assert_eq!(code(&e), "resource_limit", "{e}");
}
