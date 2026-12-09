//! Endpoint generation 1 (ClientShell) round trips using herdr's own types.

use std::io::Cursor;

use herdr_wire::api::schema::AgentStatus;
use herdr_wire::endpoint::{
    snapshot_message, EndpointClientHello, EndpointServerWelcome, BLOB_CODEC_V1,
    ENDPOINT_HELLO_KIND, ENDPOINT_PROTOCOL_GENERATION, ENDPOINT_SNAPSHOT_KIND,
    ENDPOINT_WELCOME_KIND, INPUT_CODEC_V1, SNAPSHOT_CODEC_V1, SURFACE_CODEC_V1,
};
use herdr_wire::surface::{self, apply_patch, Decoder, PatchError};
use herdr_wire::{
    read_message, write_message, CellData, ClientKeyCode, ClientKeyKind, ClientMessage,
    ClientPaneInputEvent, ClientShellPane, ClientShellSnapshot, ClientShellTab,
    ClientShellWorkspace, ClientSurfaceSize, CursorState, FrameData, PaneSurfaceFrame,
    PaneSurfacePane, PaneSurfacePatch, PaneSurfacePatchRow, ServerMessage, SurfaceGraphicsScene,
    SurfaceRect, MAX_FRAME_SIZE,
};

fn hello() -> EndpointClientHello {
    EndpointClientHello {
        generation: ENDPOINT_PROTOCOL_GENERATION,
        cell_width_px: 9,
        cell_height_px: 18,
        surface_size: ClientSurfaceSize { cols: 8, rows: 4 },
        pixel_mouse: false,
        direct_graphics: false,
        endpoint_keybindings: false,
        mouse_capture: false,
        surface_active: true,
        surface_reuse: true,
        surface_delta: true,
        surface_scroll: true,
        snapshot_codecs: vec![SNAPSHOT_CODEC_V1.into()],
        surface_codecs: vec![SURFACE_CODEC_V1.into()],
        input_codecs: vec![INPUT_CODEC_V1.into()],
        blob_codecs: vec![BLOB_CODEC_V1.into()],
    }
}

fn frame_bytes<M: serde::Serialize>(message: &M) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_message(&mut bytes, message).unwrap();
    bytes
}

#[test]
fn client_hello_frame_round_trips() {
    let message = ClientMessage::EndpointControl {
        kind: ENDPOINT_HELLO_KIND.into(),
        data: serde_json::to_string(&hello()).unwrap(),
    };
    let bytes = frame_bytes(&message);

    // Framing: u32 LE payload length, then bincode (standard config).
    let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    assert_eq!(len, bytes.len() - 4);
    // `EndpointControl` is ClientMessage variant 20 (bincode varint tag),
    // frozen for generation 1 (the retired Go codec used 20 as well).
    assert_eq!(bytes[4], 20);

    let decoded: ClientMessage = read_message(&mut Cursor::new(&bytes), MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, message);
    let ClientMessage::EndpointControl { kind, data } = decoded else {
        unreachable!()
    };
    assert_eq!(kind, "endpoint.hello.v1");
    let parsed: EndpointClientHello = serde_json::from_str(&data).unwrap();
    assert!(parsed.supports_required_codecs());
    assert_eq!(parsed, hello());
}

#[test]
fn hello_json_defaults_match_upstream() {
    // Optional fields default as herdr reads them from an older client.
    let minimal = r#"{"generation":1,"cell_width_px":0,"cell_height_px":0,
        "surface_size":{"cols":80,"rows":24},"pixel_mouse":false,"direct_graphics":false,
        "endpoint_keybindings":false,"mouse_capture":false}"#;
    let parsed: EndpointClientHello = serde_json::from_str(minimal).unwrap();
    assert!(parsed.surface_active);
    assert!(!parsed.surface_delta);
    assert!(!parsed.supports_required_codecs());
}

#[test]
fn semantic_input_frame_round_trips() {
    let message = ClientMessage::ClientShellPaneInput {
        pane_id: "p1".into(),
        events: vec![
            ClientPaneInputEvent::Key {
                code: ClientKeyCode::Char('x'),
                modifiers: 0,
                kind: ClientKeyKind::Press,
                repeat_count: 1,
                shifted_codepoint: None,
                generated_text: Some("x".into()),
                tracks_release: false,
                physical_key_id: None,
                windows_record: None,
            },
            ClientPaneInputEvent::TextCommit("你好".into()),
            ClientPaneInputEvent::Paste("a\nb".into()),
        ],
    };
    let bytes = frame_bytes(&message);
    assert_eq!(bytes[4], 13, "ClientShellPaneInput is variant 13");
    let decoded: ClientMessage = read_message(&mut Cursor::new(&bytes), MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, message);
}

fn cell(symbol: &str) -> CellData {
    CellData {
        symbol: symbol.into(),
        fg: 0,
        bg: 0,
        modifier: 0,
        skip: false,
        hyperlink: None,
    }
}

fn grid(rows: &[&str]) -> Vec<CellData> {
    rows.iter()
        .flat_map(|row| row.chars().map(|c| cell(&c.to_string())))
        .collect()
}

const W: u16 = 8;
const H: u16 = 4;

fn pane(content_revision: u64) -> PaneSurfacePane {
    let rect = SurfaceRect {
        x: 0,
        y: 0,
        width: W,
        height: H,
    };
    PaneSurfacePane {
        pane_id: "p1".into(),
        content_revision,
        rect,
        inner_rect: rect,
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
        boot_id: "boot-1".into(),
        projection_revision: 3,
        surface_revision: revision,
        frame: FrameData {
            cells: grid(rows),
            width: W,
            height: H,
            cursor: Some(CursorState {
                x: 0,
                y: 0,
                visible: true,
                shape: 0,
            }),
            hyperlinks: vec![],
            graphics: vec![],
        },
        panes: vec![pane(100 + revision)],
        splits: vec![],
        popup: None,
        graphics: SurfaceGraphicsScene::default(),
    }
}

fn snapshot() -> ClientShellSnapshot {
    ClientShellSnapshot {
        boot_id: "boot-1".into(),
        revision: 3,
        config_diagnostic: None,
        product_announcement: None,
        update_available: None,
        update_install_command: String::new(),
        server_keybindings_toml: None,
        latest_release_notes_available: false,
        integration_updates_available: false,
        worktree_directory: "/tmp/wt".into(),
        release_notes: None,
        focused_workspace_id: Some("w1".into()),
        focused_tab_id: Some("w1:t1".into()),
        focused_pane_id: Some("p1".into()),
        tab_bar_right: vec![],
        tab_bar_right_separator: String::new(),
        agent_view_label: None,
        agent_order: vec![],
        workspaces: vec![ClientShellWorkspace {
            workspace_id: "w1".into(),
            active_tab_id: "w1:t1".into(),
            new_workspace_cwd: "/home/me".into(),
            number: 1,
            label: "repo".into(),
            custom_label: false,
            branch: Some("main".into()),
            git_ahead_behind: Some((1, 0)),
            tokens: vec![],
            worktree: None,
            focused: true,
            agent_status: AgentStatus::Working,
        }],
        tabs: vec![ClientShellTab {
            tab_id: "w1:t1".into(),
            workspace_id: "w1".into(),
            number: 1,
            label: "1".into(),
            custom_label: false,
            zoomed: false,
            focused: true,
            agent_status: AgentStatus::Idle,
        }],
        panes: vec![ClientShellPane {
            pane_id: "p1".into(),
            workspace_id: "w1".into(),
            tab_id: "w1:t1".into(),
            label: None,
            cwd: Some("/home/me".into()),
            foreground_cwd: None,
            focused: true,
            right_click_passthrough: false,
        }],
        agents: vec![],
        commands: vec![],
    }
}

/// A synthetic server stream (welcome, snapshot, full surface, patch) written
/// with herdr's own encoders and read back the way a client does.
#[test]
fn server_stream_decodes_and_patch_applies() {
    let methods = vec!["client_shell.surface.set".to_string(), "pane.focus".into()];
    let welcome = EndpointServerWelcome::compatible(methods.clone());
    let base = surface(10, &["hello   ", "        ", "        ", "        "]);
    let patch = PaneSurfacePatch {
        boot_id: "boot-1".into(),
        projection_revision: 3,
        base_surface_revision: 10,
        surface_revision: 11,
        rows: vec![PaneSurfacePatchRow {
            x: 0,
            y: 1,
            cells: grid(&["$ ls"]),
        }],
        panes: vec![pane(111)],
        cursor: Some(CursorState {
            x: 4,
            y: 1,
            visible: true,
            shape: 0,
        }),
    };

    let mut stream = Vec::new();
    stream.extend(frame_bytes(&ServerMessage::EndpointControl {
        kind: ENDPOINT_WELCOME_KIND.into(),
        data: serde_json::to_string(&welcome).unwrap(),
    }));
    stream.extend(frame_bytes(&snapshot_message(&snapshot()).unwrap()));
    stream.extend(frame_bytes(&ServerMessage::PaneSurface(base.clone())));
    stream.extend(frame_bytes(&ServerMessage::PaneSurfacePatch(patch.clone())));
    let mut reader = Cursor::new(stream);

    let ServerMessage::EndpointControl { kind, data } =
        read_message(&mut reader, MAX_FRAME_SIZE).unwrap()
    else {
        panic!("welcome must be an EndpointControl");
    };
    assert_eq!(kind, ENDPOINT_WELCOME_KIND);
    let parsed: EndpointServerWelcome = serde_json::from_str(&data).unwrap();
    assert!(parsed.error.is_none());
    assert_eq!(parsed.generation, 1);
    assert_eq!(parsed.methods, methods);
    for capability in [
        surface::REUSE_CAPABILITY,
        surface::DELTA_CAPABILITY,
        surface::SCROLL_CAPABILITY,
    ] {
        assert!(parsed.capabilities.iter().any(|c| c == capability));
    }

    let ServerMessage::EndpointControl { kind, data } =
        read_message(&mut reader, MAX_FRAME_SIZE).unwrap()
    else {
        panic!("snapshot must be an EndpointControl");
    };
    assert_eq!(kind, ENDPOINT_SNAPSHOT_KIND);
    let parsed: ClientShellSnapshot = serde_json::from_str(&data).unwrap();
    assert_eq!(parsed, snapshot());

    let mut decoder = Decoder::new(true, true);
    let ServerMessage::PaneSurface(mut current) =
        decoder.decode(read_message(&mut reader, MAX_FRAME_SIZE).unwrap()).unwrap()
    else {
        panic!("expected a full surface");
    };
    assert_eq!(current, base);

    let ServerMessage::PaneSurfacePatch(read_patch) =
        decoder.decode(read_message(&mut reader, MAX_FRAME_SIZE).unwrap()).unwrap()
    else {
        panic!("expected a patch");
    };
    assert_eq!(read_patch, patch);

    // Applying it twice, or to the wrong baseline, is rejected unchanged.
    let untouched = current.clone();
    let mut wrong = untouched.clone();
    wrong.surface_revision = 9;
    assert_eq!(apply_patch(&mut wrong, &read_patch), Err(PatchError::Baseline));

    apply_patch(&mut current, &read_patch).unwrap();
    assert_eq!(
        current,
        surface(11, &["hello   ", "$ ls    ", "        ", "        "])
            .tap(|s| s.frame.cursor = patch.cursor.clone())
    );
    assert_eq!(apply_patch(&mut current, &read_patch), Err(PatchError::Baseline));
}

trait Tap: Sized {
    fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }
}
impl<T> Tap for T {}

#[test]
fn surface_delta_round_trips_through_upstream_codec() {
    let last = surface(10, &["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd"]);
    let next = surface(11, &["aaaaaaaa", "bbbXbbbb", "cccccccc", "dddddddd"]);
    let mut full = ServerMessage::PaneSurface(next.clone());
    let delta = surface::encode::delta(&last, &mut full)
        .unwrap()
        .expect("a one-cell change should be delta-encoded");
    let ServerMessage::EndpointControl { kind, .. } = &delta else {
        panic!("delta is an EndpointControl")
    };
    assert_eq!(kind, surface::DELTA_KIND);

    let mut decoder = Decoder::new(true, false);
    decoder.decode(ServerMessage::PaneSurface(last)).unwrap();
    // Through the wire, as a client would see it.
    let wire: ServerMessage =
        read_message(&mut Cursor::new(frame_bytes(&delta)), MAX_FRAME_SIZE).unwrap();
    let ServerMessage::PaneSurface(decoded) = decoder.decode(wire).unwrap() else {
        panic!("delta decodes to a full surface");
    };
    assert_eq!(decoded, next);

    // Not negotiated: rejected.
    let mut plain = Decoder::new(false, false);
    assert!(plain.decode(delta).is_err());
}

#[test]
fn surface_reuse_round_trips_through_upstream_codec() {
    let last = surface(10, &["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd"]);
    let mut next = last.clone();
    next.surface_revision = 11;
    next.projection_revision = 4;
    let expected = next.clone();
    let reuse = surface::encode::reuse(10, &mut next).unwrap().unwrap();

    let mut decoder = Decoder::new(false, false);
    decoder.decode(ServerMessage::PaneSurface(last)).unwrap();
    let ServerMessage::PaneSurface(decoded) = decoder.decode(reuse).unwrap() else {
        panic!("reuse decodes to a full surface");
    };
    assert_eq!(decoded, expected);
}

#[test]
fn surface_scroll_round_trips_through_upstream_codec() {
    let last = surface(10, &["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd"]);
    let target = surface(11, &["bbbbbbbb", "cccccccc", "dddddddd", "eeeeeeee"]);
    let patch = PaneSurfacePatch {
        boot_id: "boot-1".into(),
        projection_revision: 3,
        base_surface_revision: 10,
        surface_revision: 11,
        rows: (0..H)
            .map(|y| {
                let start = usize::from(y * W);
                PaneSurfacePatchRow {
                    x: 0,
                    y,
                    cells: target.frame.cells[start..start + usize::from(W)].to_vec(),
                }
            })
            .collect(),
        panes: vec![pane(111)],
        cursor: last.frame.cursor.clone(),
    };
    let scroll = surface::encode::scroll(&last, &patch).expect("a one-line scroll is encoded");

    let mut decoder = Decoder::new(true, true);
    decoder.decode(ServerMessage::PaneSurface(last.clone())).unwrap();
    let ServerMessage::PaneSurfacePatch(decoded) = decoder.decode(scroll).unwrap() else {
        panic!("scroll decodes to a patch");
    };
    let mut via_scroll = last.clone();
    apply_patch(&mut via_scroll, &decoded).unwrap();
    let mut via_patch = last;
    apply_patch(&mut via_patch, &patch).unwrap();
    assert_eq!(via_scroll, via_patch);
    assert_eq!(via_scroll.frame.cells, target.frame.cells);
}

/// The fixtures the retired Go codec was tested with (now in
/// `tests/fixtures/clientshell`) decode
/// with herdr's own types: the hand-written codec and upstream agree.
#[test]
fn go_codec_fixtures_decode_with_upstream_types() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clientshell");
    let read = |name: &str| -> ServerMessage {
        let bytes = std::fs::read(format!("{dir}/{name}.frame")).unwrap();
        let mut reader = Cursor::new(&bytes);
        let message = read_message(&mut reader, MAX_FRAME_SIZE).unwrap();
        assert_eq!(reader.position() as usize, bytes.len());
        message
    };

    let ServerMessage::EndpointControl { kind, data } = read("welcome") else {
        panic!("welcome")
    };
    assert_eq!(kind, ENDPOINT_WELCOME_KIND);
    let welcome: EndpointServerWelcome = serde_json::from_str(&data).unwrap();
    assert_eq!(welcome.generation, 1);
    assert!(welcome.methods.iter().any(|m| m == "client_shell.surface.set"));

    let ServerMessage::PaneSurface(surface) = read("surface") else {
        panic!("surface")
    };
    assert_eq!(surface.surface_revision, 10);
    assert_eq!((surface.frame.width, surface.frame.height), (8, 2));
    assert_eq!(surface.frame.cells.len(), 16);
    assert_eq!(surface.panes[0].content_revision, 100);
}

/// The Go fixture's snapshot JSON is not what herdr v0.9.5 sends: it omits
/// fields that upstream `ClientShellSnapshot` / `ClientShellWorkspace` /
/// `ClientShellTab` / `ClientShellPane` require (no `#[serde(default)]`), e.g.
/// `new_workspace_cwd`, `config_diagnostic`, `custom_label`. The Go decoder
/// accepts it because it defaults missing fields. Kept as evidence of that
/// divergence, not as a requirement on the Rust side.
#[test]
#[ignore = "tests/fixtures/clientshell/snapshot.frame omits fields herdr v0.9.5 requires (e.g. workspaces[].new_workspace_cwd); the Go codec is laxer than upstream"]
fn go_codec_snapshot_fixture_decodes_with_upstream_types() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/clientshell/snapshot.frame"
    );
    let bytes = std::fs::read(path).unwrap();
    let ServerMessage::EndpointControl { kind, data } =
        read_message(&mut Cursor::new(&bytes), MAX_FRAME_SIZE).unwrap()
    else {
        panic!("snapshot")
    };
    assert_eq!(kind, ENDPOINT_SNAPSHOT_KIND);
    let snapshot: ClientShellSnapshot = serde_json::from_str(&data).unwrap();
    assert_eq!(snapshot.boot_id, "synthetic-boot");
}
