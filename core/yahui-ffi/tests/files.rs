//! The files API as Swift drives it: one-shot calls, a chunked read loop
//! (progress = next_offset / size), a file's change notice and the tree
//! cache, and media streams, for a machine behind the hub's bridge.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, HubProc, Src, World, TIMEOUT};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yahui_client::media::{NEXT_MAX, PIPE_BYTES};
use yahui_ffi::*;
use yahui_protocol::forward::WINDOW;

async fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_read_watch_and_tree() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(proj.join("docs")).unwrap();
    std::fs::write(proj.join("docs/a.md"), "# a\n").unwrap();
    let body = "x".repeat(600 * 1024);
    std::fs::write(proj.join("big.txt"), &body).unwrap();
    std::fs::write(proj.join("bin.dat"), b"\0\x01\x02").unwrap();
    let a = w.source("A").start();
    let b = w
        .source_env("B", &[("YAHUI_TEST_FILES_POLL_MS", "100")])
        .start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let bm = b.machine_id();
    wait_hub_online(&ha, &[a.machine_id(), bm.clone()]).await;
    b.apply(
        "workspace.create",
        json!({"folder": proj.to_str().unwrap()}),
    );
    // The source publishes it on its next refresh.
    let t0 = std::time::Instant::now();
    while !b.catalog().workspaces().any(|w| w.label == "proj") {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(20),
            "the workspace never appeared"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let invite = serde_json::to_string(&ha.device("phone", "read")).unwrap();
    let c = YahuiClient::new(
        invite,
        ClientConfig {
            connect_timeout_ms: 3000,
            ..ClientConfig::default()
        },
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(bm.clone()).unwrap();
    let ws = until("the workspace", || {
        c.catalog(bm.clone())?
            .workspaces
            .into_iter()
            .find(|w| w.label == "proj")
            .map(|w| w.id)
    })
    .await;
    let scope = FileScopeRecord::Workspace {
        workspace_id: ws.clone(),
    };

    let l = c
        .clone()
        .files_list(bm.clone(), scope.clone(), String::new(), Some(2), None)
        .await
        .unwrap();
    assert_eq!(l.root.scope, scope);
    assert_eq!(l.dirs.len(), 2);
    assert_eq!(l.dirs[0].entries[0].name, "docs");
    assert_eq!(l.dirs[0].entries[0].children.as_deref(), Some("loaded"));

    // The read loop Swift runs.
    let (mut off, mut rev, mut text, mut chunks) = (0u64, None::<String>, String::new(), 0);
    loop {
        let ch = c
            .clone()
            .files_read(
                bm.clone(),
                scope.clone(),
                "big.txt".into(),
                off,
                None,
                rev.clone(),
            )
            .await
            .unwrap();
        assert_eq!(ch.kind, "text");
        text.push_str(ch.text.as_deref().unwrap());
        rev = Some(ch.revision);
        off = ch.next_offset;
        chunks += 1;
        if ch.eof {
            break;
        }
    }
    assert_eq!((text.len(), chunks), (body.len(), 3));
    match c
        .clone()
        .files_read(bm.clone(), scope.clone(), "bin.dat".into(), 0, None, None)
        .await
    {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "binary"),
        other => panic!("{other:?}"),
    }
    let st = c
        .clone()
        .files_stat(bm.clone(), scope.clone(), "docs/a.md".into(), None)
        .await
        .unwrap();
    assert_eq!((st.stat.kind.as_str(), st.stat.size), ("file", 4));
    let r = c
        .clone()
        .files_resolve(
            bm.clone(),
            "docs/a.md#L3".into(),
            Some(ws.clone()),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!((r.path.as_str(), r.line), ("docs/a.md", Some(3)));

    // A file's change notice.
    let fw = c.watch_file(bm.clone(), scope.clone(), "docs/a.md".into());
    let first = tokio::time::timeout(TIMEOUT, fw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(first, FileWatchEventRecord::Changed { stat: Some(_), .. }),
        "{first:?}"
    );
    std::fs::write(proj.join("docs/a.md"), "# changed\n").unwrap();
    let ev = tokio::time::timeout(TIMEOUT, fw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, FileWatchEventRecord::Changed { stat: Some(s), .. } if s.size == 10),
        "{ev:?}"
    );
    fw.close();
    assert!(fw.clone().next().await.is_none());

    // The tree cache.
    let t = c.file_tree(bm.clone(), scope.clone());
    assert!(t.expand(String::new()).is_none());
    let ev = tokio::time::timeout(TIMEOUT, t.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, FileTreeEventRecord::Loaded { paths } if paths.contains(&"docs".to_owned())),
        "{ev:?}"
    );
    let docs = t.expand("docs".into()).expect("prefetched");
    assert_eq!(docs.entries[0].name, "a.md");
    assert_eq!(t.root().unwrap().dir.as_deref(), proj.to_str());
    t.close();
    assert!(t.clone().next().await.is_none());
}

// ---------------------------------------------------------------------
// Media streams (`files_stream`), as the system player's loader drives them.

/// A video: an MP4 file type box, then bytes that repeat nowhere.
fn video(len: usize) -> Vec<u8> {
    let mut v = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".to_vec();
    let mut x: u32 = 0x2545_f491;
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.push(x as u8);
    }
    v
}

/// Machine B behind hub HA, its workspace `proj` holding the video
/// `a.mp4`, and a read device's client.
struct Media {
    c: Arc<YahuiClient>,
    bm: String,
    scope: FileScopeRecord,
    proj: std::path::PathBuf,
    body: Vec<u8>,
    ha: HubProc,
    b: Src,
    _a: Src,
    _w: World,
}

async fn media(len: usize) -> Media {
    let w = World::new();
    let proj = std::fs::canonicalize(w.root()).unwrap().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let body = video(len);
    std::fs::write(proj.join("a.mp4"), &body).unwrap();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let bm = b.machine_id();
    wait_hub_online(&ha, &[a.machine_id(), bm.clone()]).await;
    b.apply("workspace.create", json!({"folder": proj.to_str().unwrap()}));
    let t0 = Instant::now();
    while !b.catalog().workspaces().any(|w| w.label == "proj") {
        assert!(t0.elapsed() < TIMEOUT, "the workspace never appeared");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let invite = serde_json::to_string(&ha.device("phone", "read")).unwrap();
    let c = YahuiClient::new(
        invite,
        ClientConfig {
            connect_timeout_ms: 3000,
            ..ClientConfig::default()
        },
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(bm.clone()).unwrap();
    let ws = until("the workspace", || {
        c.catalog(bm.clone())?
            .workspaces
            .into_iter()
            .find(|w| w.label == "proj")
            .map(|w| w.id)
    })
    .await;
    Media {
        c,
        bm,
        scope: FileScopeRecord::Workspace { workspace_id: ws },
        proj,
        body,
        ha,
        b,
        _a: a,
        _w: w,
    }
}

impl Media {
    async fn read(&self) -> FileChunkRecord {
        self.c
            .clone()
            .files_read(self.bm.clone(), self.scope.clone(), "a.mp4".into(), 0, None, None)
            .await
            .unwrap()
    }

    async fn open(
        &self,
        revision: &str,
        offset: u64,
        length: Option<u64>,
    ) -> Result<Arc<FileStream>, FfiError> {
        self.c
            .clone()
            .files_stream(
                self.bm.clone(),
                self.scope.clone(),
                "a.mp4".into(),
                revision.into(),
                offset,
                length,
            )
            .await
    }
}

async fn next(s: &Arc<FileStream>) -> Result<Option<Vec<u8>>, FfiError> {
    let r = tokio::time::timeout(TIMEOUT, s.clone().next())
        .await
        .expect("next() in time");
    if let Ok(Some(b)) = &r {
        assert!(!b.is_empty() && b.len() <= NEXT_MAX, "{} bytes", b.len());
    }
    r
}

async fn rest(s: &Arc<FileStream>) -> Result<Vec<u8>, FfiError> {
    let mut out = Vec::new();
    while let Some(b) = next(s).await? {
        out.extend_from_slice(&b);
    }
    Ok(out)
}

fn code<T>(r: Result<T, FfiError>) -> String {
    match r {
        Err(FfiError::Refused { code, .. }) => code,
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("not refused"),
    }
}

/// Media streams the machine's log says ended with a reset for `reason`.
fn ended(src: &Src, reason: &str) -> usize {
    let reason = format!("reason: \"{reason}\"");
    std::fs::read_to_string(src.dir.join("daemon.log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("media stream ended") && l.contains(&reason))
        .count()
}

/// Bytes machine `m` has sent as stream frames on the hub's link, by its
/// own meter (Network Debug), once the count has stood for a second.
async fn sent(feed: &Arc<NetworkDebugFeed>, m: &str) -> u64 {
    let deadline = Instant::now() + TIMEOUT;
    let mut last: Option<(u64, Instant)> = None;
    loop {
        assert!(Instant::now() < deadline, "no steady count of {m}'s stream bytes");
        let r = tokio::time::timeout(TIMEOUT, feed.next())
            .await
            .unwrap()
            .expect("a report");
        let v: serde_json::Value = serde_json::from_str(&r).unwrap();
        let links: Vec<serde_json::Value> = v["hubs"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|h| h["hub"]["sources"].as_array().cloned().unwrap_or_default())
            .filter(|s| s["machine_id"] == m)
            .flat_map(|s| s["source"]["connections"].as_array().cloned().unwrap_or_default())
            .filter(|c| c["this_link"] == true)
            .collect();
        if links.is_empty() {
            continue;
        }
        let n: u64 = links
            .iter()
            .flat_map(|c| c["traffic"]["purposes"].as_array().cloned().unwrap_or_default())
            .filter(|p| p["purpose"] == "forward")
            .map(|p| p["out"]["bytes"].as_u64().unwrap())
            .sum();
        match last {
            Some((x, since)) if x == n => {
                if since.elapsed() >= Duration::from_secs(1) {
                    return n;
                }
            }
            _ => last = Some((n, Instant::now())),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn media_ranges_cancel_back_pressure_and_change() {
    let m = media(3 << 20).await;
    let body = &m.body;
    let size = body.len() as u64;
    // files_read gives the facts of a media file, no bytes.
    let meta = m.read().await;
    assert_eq!(
        (meta.kind.as_str(), meta.mime.as_deref(), meta.size),
        ("media", Some("video/mp4"), size)
    );
    assert_eq!((meta.next_offset, meta.eof), (0, true));
    assert!(meta.data.is_none() && meta.text.is_none());
    let rev = meta.revision;

    // Three ranges as the system player asks for them: the first two
    // bytes, from an offset to the end, the last bytes.
    for (offset, length) in [(0, Some(2)), (1000, None), (size - 70_000, Some(70_000))] {
        let s = m.open(&rev, offset, length).await.unwrap();
        let end = length.map_or(size, |l| offset + l);
        let got = rest(&s).await.unwrap();
        assert!(
            got[..] == body[offset as usize..end as usize],
            "{offset}+{length:?}: {} bytes",
            got.len()
        );
    }

    // cancel() ends the machine's stream with RESET closed.
    let closed = ended(&m.b, "closed");
    let s = m.open(&rev, 0, None).await.unwrap();
    let first = next(&s).await.unwrap().unwrap();
    assert!(first[..] == body[..first.len()]);
    s.cancel();
    assert!(next(&s).await.unwrap().is_none());
    until("the machine's stream reset with closed", || {
        (ended(&m.b, "closed") > closed).then_some(())
    })
    .await;
    drop(s);

    // A consumer that does not ask: the machine stops once the window and
    // the client's pipe are full; asked again, every byte comes.
    let feed = m.c.network_debug(250);
    let before = sent(&feed, &m.bm).await;
    let s = m.open(&rev, 0, None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = sent(&feed, &m.bm).await - before;
    let most = u64::from(WINDOW) + PIPE_BYTES as u64;
    assert!(
        held >= PIPE_BYTES as u64 && held <= most + 4096,
        "{held} bytes sent to a consumer that does not ask (at most {most})"
    );
    assert!(rest(&s).await.unwrap() == *body);
    assert_eq!(ended(&m.b, "flow_control"), 0);
    feed.close();

    // The file shrinks under a stream: the bytes before come, then
    // revision_conflict.
    let s = m.open(&rev, 0, None).await.unwrap();
    let mut got = next(&s).await.unwrap().unwrap();
    std::fs::write(m.proj.join("a.mp4"), &body[..100 * 1024]).unwrap();
    let r = loop {
        match next(&s).await {
            Ok(Some(b)) => got.extend_from_slice(&b),
            r => break r,
        }
    };
    assert_eq!(code(r), "revision_conflict");
    assert!(got[..] == body[..got.len()]);
    // Its old revision is refused at the open.
    assert_eq!(code(m.open(&rev, 0, None).await), "revision_conflict");
}

/// The hub goes away in the middle of a stream and comes back on the same
/// address: the stream goes on from the first byte not handed out, and the
/// bytes stay the file's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_media_stream_outlives_a_hub_restart() {
    let mut m = media(3 << 20).await;
    let rev = m.read().await.revision;
    let s = m.open(&rev, 0, None).await.unwrap();
    let mut got = Vec::new();
    while got.len() < 300 * 1024 {
        got.extend_from_slice(&next(&s).await.unwrap().unwrap());
    }
    tokio::task::block_in_place(|| {
        m.ha.kill();
        m.ha.spawn();
    });
    got.extend_from_slice(&rest(&s).await.unwrap());
    assert!(
        got == m.body,
        "{} of {} bytes, first difference at {:?}",
        got.len(),
        m.body.len(),
        got.iter().zip(&m.body).position(|(a, b)| a != b)
    );
}
