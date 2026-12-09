//! The async ClientShell connection against a scripted in-process server
//! that writes Herdr's own wire messages: handshake, single latest-state frame
//! slot per pane, endpoint requests with chunked responses, baseline reset and
//! resync, effects FIFO overflow.

use std::time::Duration;

use herdr_client::shell::input::type_text;
use herdr_client::wire::endpoint::{
    snapshot_message, EndpointClientHello, EndpointServerWelcome, ENDPOINT_HELLO_KIND,
    ENDPOINT_WELCOME_KIND,
};
use herdr_client::wire::{
    CellData, ClientMessage, ClientShellSnapshot, CursorState, FrameData, PaneSurfaceFrame,
    PaneSurfacePane, PaneSurfacePatch, PaneSurfacePatchRow, ServerMessage, SurfaceGraphicsScene,
    SurfaceRect, MAX_FRAME_SIZE,
};
use herdr_client::{CloseReason, ResetReason, ShellConnection, ShellEvent, ShellOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

const W: u16 = 6;
const H: u16 = 2;
const WAIT: Duration = Duration::from_secs(5);

fn cells(rows: &[&str]) -> Vec<CellData> {
    rows.iter()
        .flat_map(|r| r.chars())
        .map(|c| CellData {
            symbol: c.to_string(),
            fg: 0,
            bg: 0,
            modifier: 0,
            skip: false,
            hyperlink: None,
        })
        .collect()
}

fn pane() -> PaneSurfacePane {
    let r = SurfaceRect {
        x: 0,
        y: 0,
        width: W,
        height: H,
    };
    PaneSurfacePane {
        pane_id: "w1:p1".into(),
        content_revision: 1,
        rect: r,
        inner_rect: r,
        scrollbar_rect: None,
        scroll: None,
        focused: true,
        mouse_reporting: false,
        sgr_pixel_mouse: false,
        alternate_screen_active: false,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn surface(revision: u64, rows: &[&str]) -> PaneSurfaceFrame {
    PaneSurfaceFrame {
        boot_id: "boot".into(),
        projection_revision: 1,
        surface_revision: revision,
        frame: FrameData {
            cells: cells(rows),
            width: W,
            height: H,
            cursor: Some(CursorState {
                x: 0,
                y: 1,
                visible: true,
                shape: 0,
            }),
            hyperlinks: vec![],
            graphics: vec![],
        },
        panes: vec![pane()],
        splits: vec![],
        popup: None,
        graphics: SurfaceGraphicsScene::default(),
    }
}

fn patch(base: u64, text: &str) -> PaneSurfacePatch {
    PaneSurfacePatch {
        boot_id: "boot".into(),
        projection_revision: 1,
        base_surface_revision: base,
        surface_revision: base + 1,
        rows: vec![PaneSurfacePatchRow {
            x: 0,
            y: 1,
            cells: cells(&[text]),
        }],
        panes: vec![pane()],
        cursor: None,
    }
}

fn snapshot() -> ClientShellSnapshot {
    let json = serde_json::json!({
        "boot_id": "boot", "revision": 1, "config_diagnostic": null,
        "product_announcement": null, "update_available": null,
        "update_install_command": "", "server_keybindings_toml": null,
        "latest_release_notes_available": false, "integration_updates_available": false,
        "worktree_directory": "", "release_notes": null,
        "focused_workspace_id": "w1", "focused_tab_id": "w1:t1", "focused_pane_id": "w1:p1",
        "tab_bar_right": [], "tab_bar_right_separator": "", "agent_view_label": null,
        "agent_order": [], "workspaces": [], "tabs": [], "panes": [], "agents": [], "commands": []
    });
    serde_json::from_value(json).unwrap()
}

struct Peer(UnixStream);

impl Peer {
    async fn send(&mut self, message: &ServerMessage) {
        let mut bytes = Vec::new();
        herdr_client::wire::write_message(&mut bytes, message).unwrap();
        self.0.write_all(&bytes).await.unwrap();
    }

    async fn recv(&mut self) -> ClientMessage {
        let mut prefix = [0u8; 4];
        self.0.read_exact(&mut prefix).await.unwrap();
        let len = u32::from_le_bytes(prefix) as usize;
        let mut frame = prefix.to_vec();
        frame.resize(4 + len, 0);
        self.0.read_exact(&mut frame[4..]).await.unwrap();
        herdr_client::wire::read_message(&mut std::io::Cursor::new(frame), MAX_FRAME_SIZE).unwrap()
    }

    /// Reads the next endpoint request and returns (boot_id, request json).
    async fn endpoint_request(&mut self) -> (String, serde_json::Value) {
        loop {
            match self.recv().await {
                ClientMessage::ClientShellEndpointRequest { boot_id, request } => {
                    return (boot_id, serde_json::from_str(&request).unwrap())
                }
                _ => continue,
            }
        }
    }

    async fn respond(&mut self, id: &str, result: serde_json::Value) {
        let body = serde_json::json!({"id": id, "result": result})
            .to_string()
            .into_bytes();
        // Two chunks, as Herdr does for large responses.
        let (a, b) = body.split_at(body.len() / 2);
        for (data, final_chunk) in [(a, false), (b, true)] {
            self.send(&ServerMessage::ClientShellEndpointResponseChunk {
                boot_id: "boot".into(),
                request_id: id.into(),
                final_chunk,
                data: data.to_vec(),
            })
            .await;
        }
    }
}

async fn start(options: ShellOptions) -> (ShellConnection, Peer, tempfile::TempDir) {
    let dir = tempfile::Builder::new()
        .prefix("hcf")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().join("c.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut peer = Peer(stream);
        let ClientMessage::EndpointControl { kind, data } = peer.recv().await else {
            panic!("hello")
        };
        assert_eq!(kind, ENDPOINT_HELLO_KIND);
        let hello: EndpointClientHello = serde_json::from_str(&data).unwrap();
        assert!(hello.supports_required_codecs());
        assert_eq!(hello.generation, 1);
        let welcome = EndpointServerWelcome::compatible(vec!["client_shell.surface.set".into()]);
        peer.send(&ServerMessage::EndpointControl {
            kind: ENDPOINT_WELCOME_KIND.into(),
            data: serde_json::to_string(&welcome).unwrap(),
        })
        .await;
        peer.send(&snapshot_message(&snapshot()).unwrap()).await;
        peer
    };
    let (client, peer) = tokio::join!(ShellConnection::connect(&path, options), server);
    (client.unwrap(), peer, dir)
}

fn row(frame: &herdr_client::PaneFrame, r: u16) -> String {
    let mut p = vt100::Parser::new(frame.rows, frame.cols, 0);
    p.process(&frame.ansi);
    p.screen()
        .contents_between(r, 0, r, frame.cols)
        .trim_end()
        .to_owned()
}

#[tokio::test]
async fn latest_frame_slot_endpoint_request_and_reset() {
    let (client, mut peer, _dir) = start(ShellOptions {
        cols: W,
        rows: H,
        ..ShellOptions::default()
    })
    .await;
    assert_eq!(client.snapshot().unwrap().boot_id, "boot");

    peer.send(&ServerMessage::PaneSurface(surface(
        1,
        &["hello ", "      "],
    )))
    .await;
    let f = client.wait_frame("w1:p1", WAIT, |_| true).await.unwrap();
    assert_eq!(row(&f, 0), "hello");
    assert!(client.take_frame("w1:p1").is_some());
    assert!(client.take_frame("w1:p1").is_none(), "taken");

    // Many updates while the consumer is not reading: one slot, latest wins.
    for i in 0..50u64 {
        peer.send(&ServerMessage::PaneSurfacePatch(patch(
            1 + i,
            &format!("n{i:<5}"),
        )))
        .await;
    }
    client
        .wait_frame("w1:p1", WAIT, |f| f.surface_revision == 51)
        .await
        .unwrap();
    let pending = client.take_pending_frames();
    assert_eq!(pending.len(), 1);
    assert_eq!(row(&pending[0], 1), "n49");
    assert!(client.take_pending_frames().is_empty());

    // Input goes out as semantic events.
    client.send_input("w1:p1", type_text("x")).await.unwrap();
    match peer.recv().await {
        ClientMessage::ClientShellPaneInput { pane_id, events } => {
            assert_eq!(pane_id, "w1:p1");
            assert_eq!(events.len(), 1);
        }
        other => panic!("{other:?}"),
    }

    // Endpoint request with a chunked response, correlated by id and boot.
    let request = tokio::spawn({
        let client = std::sync::Arc::new(client);
        let c = client.clone();
        async move { (c.view_tab("w1:t2").await, client) }
    });
    let (boot, req) = peer.endpoint_request().await;
    assert_eq!(boot, "boot");
    assert_eq!(req["method"], "tab.focus");
    assert_eq!(req["params"]["tab_id"], "w1:t2");
    peer.respond(
        req["id"].as_str().unwrap(),
        serde_json::json!({"type": "ok"}),
    )
    .await;
    let (result, client) = request.await.unwrap();
    result.unwrap();

    // Herdr's error code is surfaced.
    let request = tokio::spawn({
        let c = client.clone();
        async move { c.view_tab("nope").await }
    });
    let (_, req) = peer.endpoint_request().await;
    let id = req["id"].as_str().unwrap().to_owned();
    peer.send(&ServerMessage::ClientShellEndpointResponseChunk {
        boot_id: "boot".into(),
        request_id: id.clone(),
        final_chunk: true,
        data: serde_json::json!({"id": id, "error": {"code": "stale_boot", "message": "m"}})
            .to_string()
            .into_bytes(),
    })
    .await;
    match request.await.unwrap() {
        Err(herdr_client::ShellError::Endpoint { code, .. }) => assert_eq!(code, "stale_boot"),
        other => panic!("{other:?}"),
    }

    // A patch against the wrong base: reset event, surface dropped, and the
    // client asks for a fresh full surface with surface.set(true).
    peer.send(&ServerMessage::PaneSurfacePatch(patch(7, "bad   ")))
        .await;
    let (_, req) = peer.endpoint_request().await;
    assert_eq!(req["method"], "client_shell.surface.set");
    assert_eq!(req["params"]["active"], true);
    peer.respond(
        req["id"].as_str().unwrap(),
        serde_json::json!({"type": "client_shell_surface_set", "active": true, "projection_revision": 2}),
    )
    .await;
    loop {
        match tokio::time::timeout(WAIT, client.next_event())
            .await
            .unwrap()
        {
            Some(ShellEvent::Reset(ResetReason::PatchRejected(_))) => break,
            Some(_) => continue,
            None => panic!("closed"),
        }
    }
    assert!(client.surface().is_none());
    peer.send(&ServerMessage::PaneSurface(surface(
        60,
        &["again ", "      "],
    )))
    .await;
    let f = client
        .wait_frame("w1:p1", WAIT, |f| f.surface_revision == 60)
        .await
        .unwrap();
    assert_eq!(row(&f, 0), "again");
    assert_eq!(client.stats().resets, 1);

    // Shutdown then EOF: closed with the server's reason.
    peer.send(&ServerMessage::ServerShutdown {
        reason: Some("stopping".into()),
    })
    .await;
    drop(peer);
    let reason = tokio::time::timeout(WAIT, client.closed()).await.unwrap();
    assert_eq!(reason, CloseReason::ServerShutdown(Some("stopping".into())));
}

#[tokio::test]
async fn effects_fifo_overflow_closes_the_connection() {
    let (client, mut peer, _dir) = start(ShellOptions {
        effects_capacity: 3,
        ..ShellOptions::default()
    })
    .await;
    for i in 0..3 {
        peer.send(&ServerMessage::Clipboard {
            data: format!("c{i}"),
        })
        .await;
    }
    // Three fit; they come out in order.
    for i in 0..3 {
        let e = tokio::time::timeout(WAIT, client.next_event())
            .await
            .unwrap();
        assert_eq!(
            e,
            Some(ShellEvent::Clipboard {
                data: format!("c{i}")
            })
        );
    }
    for i in 0..10 {
        peer.send(&ServerMessage::Clipboard {
            data: format!("d{i}"),
        })
        .await;
    }
    let reason = tokio::time::timeout(WAIT, client.closed()).await.unwrap();
    assert_eq!(reason, CloseReason::EffectsOverflow);
    // What was queued is still delivered, in order, then the FIFO ends.
    let mut drained = Vec::new();
    while let Some(e) = client.next_event().await {
        drained.push(e);
    }
    assert_eq!(drained.len(), 3);
    assert_eq!(drained[0], ShellEvent::Clipboard { data: "d0".into() });
}
