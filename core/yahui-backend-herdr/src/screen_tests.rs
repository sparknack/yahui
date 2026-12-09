//! `Session::terminal_screen` against a scripted Herdr JSON API: the screen
//! an agent's reader classifies is the live screen, also while the pane is
//! scrolled back (seen in use: with the input box scrolled out of
//! view, sending was refused as an unrecognised screen).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use herdr_client::SessionSockets;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

use crate::session::{Session, SessionConfig};

const PANE: &str = "w1:p1";
const TERM: &str = "term_1";
const ROWS: u64 = 4;
/// What the scrolled viewport shows (transcript, no input box).
const VIEWPORT: &str = "an earlier answer\nmore of it\n\n";
/// The live screen's last rows (what the agent draws now).
const LIVE: &str = "the latest answer\n\n status > model\n╰─ \n";

fn snapshot(offset: u64) -> serde_json::Value {
    serde_json::json!({
        "agents": [], "focused_pane_id": PANE, "focused_tab_id": "w1:t1", "focused_workspace_id": "w1",
        "layouts": [], "protocol": 22, "version": "0.9.5",
        "panes": [{"agent_status": "idle", "cwd": "/", "focused": true, "pane_id": PANE, "revision": 0,
                   "scroll": {"max_offset_from_bottom": 40, "offset_from_bottom": offset, "viewport_rows": ROWS},
                   "tab_id": "w1:t1", "terminal_id": TERM, "workspace_id": "w1"}],
        "tabs": [], "workspaces": []
    })
}

/// A JSON API that answers `session.snapshot` (the pane scrolled back by
/// `offset` rows) and `pane.read` like Herdr 0.9.5: `visible` is the
/// viewport, `recent` the live screen's bottom rows. Records each read's
/// parameters.
async fn fake(offset: u64) -> (tempfile::TempDir, SessionSockets, Arc<Mutex<Vec<serde_json::Value>>>) {
    let dir = tempfile::Builder::new().prefix("ybs").tempdir_in("/tmp").unwrap();
    let sockets = SessionSockets { api: dir.path().join("api.sock"), client: dir.path().join("client.sock") };
    let api = UnixListener::bind(&sockets.api).unwrap();
    let reads = Arc::new(Mutex::new(Vec::new()));
    let log = reads.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = api.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let result = match req["method"].as_str().unwrap() {
                    "session.snapshot" => serde_json::json!({"type": "session_snapshot", "snapshot": snapshot(offset)}),
                    "pane.read" => {
                        let p = &req["params"];
                        log.lock().unwrap().push(p.clone());
                        let text = match p["source"].as_str().unwrap() {
                            "visible" => VIEWPORT.to_owned(),
                            "recent" => {
                                // The last `lines` rows of the live screen.
                                let n = p["lines"].as_u64().unwrap_or(80) as usize;
                                let rows: Vec<&str> = LIVE.split_inclusive('\n').collect();
                                rows[rows.len().saturating_sub(n)..].concat()
                            }
                            other => panic!("unexpected source {other}"),
                        };
                        serde_json::json!({"type": "pane_read", "read": {
                            "pane_id": PANE, "workspace_id": "w1", "tab_id": "w1:t1",
                            "source": p["source"], "format": p["format"], "text": text,
                            "revision": 1, "truncated": false}})
                    }
                    other => panic!("unexpected method {other}"),
                };
                let resp = serde_json::json!({"id": req["id"], "result": result});
                w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
            });
        }
    });
    (dir, sockets, reads)
}

fn session(sockets: &SessionSockets) -> Arc<Session> {
    let s = Session::new(SessionConfig { name: "default".into(), sockets: sockets.clone(), reconcile: Duration::from_secs(30) });
    s.set_online_for_test("e1");
    s
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

/// Scrolled back: the read is the live screen (`recent`, as many rows as
/// the viewport, with styles), not the viewport the user scrolled to.
#[test]
fn a_scrolled_pane_reads_the_live_screen() {
    let rt = runtime();
    rt.block_on(async {
        let (_dir, sockets, reads) = fake(12).await;
        let screen = session(&sockets).terminal_screen(TERM).await.unwrap();
        assert!(screen.ansi);
        assert_eq!(screen.text, LIVE);
        let reads = reads.lock().unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0]["source"], "recent");
        assert_eq!(reads[0]["lines"], ROWS);
        assert_eq!(reads[0]["format"], "ansi");
    });
}

/// At the bottom: the visible screen, as before.
#[test]
fn a_pane_at_the_bottom_reads_the_visible_screen() {
    let rt = runtime();
    rt.block_on(async {
        let (_dir, sockets, reads) = fake(0).await;
        let screen = session(&sockets).terminal_screen(TERM).await.unwrap();
        assert_eq!(screen.text, VIEWPORT);
        assert_eq!(reads.lock().unwrap()[0]["source"], "visible");
    });
}
