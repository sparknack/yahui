//! Tab views against a scripted in-process Herdr (JSON API socket and
//! ClientShell socket writing Herdr's own wire messages): when the first
//! surface of the viewed tab arrives relative to `open`, and what a view does
//! when it arrives late or never.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use herdr_client::wire::endpoint::{
    snapshot_message, EndpointServerWelcome, ENDPOINT_HELLO_KIND, ENDPOINT_WELCOME_KIND,
};
use herdr_client::wire::{
    CellData, ClientMessage, ClientShellSnapshot, CursorState, FrameData, PaneSurfaceFrame,
    PaneSurfacePane, PaneSurfaceScrollMetrics, ServerMessage, SurfaceGraphicsScene, SurfaceRect,
    MAX_FRAME_SIZE,
};
use herdr_client::SessionSockets;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, Notify};
use yahui_source::view::{view_channel, ViewEvents, ViewItem, ViewLimits, ViewRequest, ViewTarget};

use super::*;
use crate::session::{Session, SessionConfig};

const W: u16 = 20;
const H: u16 = 4;
const TAB: &str = "w1:t1";
const PANE: &str = "w1:p1";
const TERM: &str = "term_1";

/// When the fake sends the viewed tab's first surface.
#[derive(Clone, Copy, PartialEq)]
enum Surface {
    /// When the test releases it.
    OnRelease,
    /// When the test releases it, with a program that reports the mouse.
    OnReleaseMouse,
    /// When the test releases it, scrolled back 2 rows into 10 rows of
    /// scrollback, at content revision 7.
    OnReleaseScrolled,
    /// Only in answer to `client_shell.surface.set {active: true}`.
    OnSurfaceSet,
    /// Never.
    Never,
}

struct Fake {
    _dir: tempfile::TempDir,
    sockets: SessionSockets,
    release: mpsc::UnboundedSender<()>,
    surface_sets: Arc<AtomicUsize>,
    /// `ClientShellFocus` and `pane.focus` as the fake saw them, in order.
    focus_log: Arc<Mutex<Vec<String>>>,
    /// `pane.selection.read` params as the fake saw them.
    selection_log: Arc<Mutex<Vec<serde_json::Value>>>,
}

/// Endpoint methods the fake's welcome lists by default.
fn default_methods() -> Vec<String> {
    vec!["client_shell.surface.set".into()]
}

fn session_snapshot() -> serde_json::Value {
    serde_json::json!({
        "agents": [], "focused_pane_id": PANE, "focused_tab_id": TAB, "focused_workspace_id": "w1",
        "layouts": [], "protocol": 22, "version": "0.9.5",
        "panes": [{"agent_status": "unknown", "cwd": "/", "focused": true, "foreground_cwd": "/",
                   "pane_id": PANE, "revision": 0,
                   "scroll": {"max_offset_from_bottom": 0, "offset_from_bottom": 0, "viewport_rows": H},
                   "tab_id": TAB, "terminal_id": TERM, "workspace_id": "w1"}],
        "tabs": [{"agent_status": "unknown", "focused": true, "label": "1", "number": 1,
                  "pane_count": 1, "tab_id": TAB, "workspace_id": "w1"},
                 {"agent_status": "unknown", "focused": false, "label": "2", "number": 2,
                  "pane_count": 0, "tab_id": "w1:t2", "workspace_id": "w1"}],
        "workspaces": [{"active_tab_id": TAB, "agent_status": "unknown", "focused": true,
                        "label": "w", "number": 1, "pane_count": 1, "tab_count": 2,
                        "workspace_id": "w1"}]
    })
}

fn shell_snapshot(revision: u64, tab: &str) -> ServerMessage {
    let s: ClientShellSnapshot = serde_json::from_value(serde_json::json!({
        "boot_id": "boot", "revision": revision, "config_diagnostic": null,
        "product_announcement": null, "update_available": null,
        "update_install_command": "", "server_keybindings_toml": null,
        "latest_release_notes_available": false, "integration_updates_available": false,
        "worktree_directory": "", "release_notes": null,
        "focused_workspace_id": "w1", "focused_tab_id": tab, "focused_pane_id": null,
        "tab_bar_right": [], "tab_bar_right_separator": "", "agent_view_label": null,
        "agent_order": [], "workspaces": [], "tabs": [], "panes": [], "agents": [], "commands": []
    }))
    .unwrap();
    snapshot_message(&s).unwrap()
}

fn surface(projection: u64) -> ServerMessage {
    surface_with(projection, false)
}

fn surface_with(projection: u64, mouse_reporting: bool) -> ServerMessage {
    surface_scrolled(projection, mouse_reporting, None, 1)
}

fn surface_scrolled(
    projection: u64,
    mouse_reporting: bool,
    scroll: Option<PaneSurfaceScrollMetrics>,
    content_revision: u64,
) -> ServerMessage {
    let rect = SurfaceRect {
        x: 0,
        y: 0,
        width: W,
        height: H,
    };
    let cells = (0..W * H)
        .map(|i| CellData {
            symbol: if i == 0 { "$".into() } else { " ".into() },
            fg: 0,
            bg: 0,
            modifier: 0,
            skip: false,
            hyperlink: None,
        })
        .collect();
    ServerMessage::PaneSurface(PaneSurfaceFrame {
        boot_id: "boot".into(),
        projection_revision: projection,
        surface_revision: 1,
        frame: FrameData {
            cells,
            width: W,
            height: H,
            cursor: Some(CursorState {
                x: 2,
                y: 0,
                visible: true,
                shape: 0,
            }),
            hyperlinks: vec![],
            graphics: vec![],
        },
        panes: vec![PaneSurfacePane {
            pane_id: PANE.into(),
            content_revision,
            rect,
            inner_rect: rect,
            scrollbar_rect: None,
            scroll,
            focused: true,
            mouse_reporting,
            sgr_pixel_mouse: false,
            alternate_screen_active: false,
            pixel_width: 0,
            pixel_height: 0,
        }],
        splits: vec![],
        popup: None,
        graphics: SurfaceGraphicsScene::default(),
    })
}

async fn send(s: &mut UnixStream, m: &ServerMessage) {
    let mut bytes = Vec::new();
    herdr_client::wire::write_message(&mut bytes, m).unwrap();
    s.write_all(&bytes).await.unwrap();
}

async fn recv(s: &mut UnixStream) -> Option<ClientMessage> {
    let mut prefix = [0u8; 4];
    s.read_exact(&mut prefix).await.ok()?;
    let len = u32::from_le_bytes(prefix) as usize;
    let mut frame = prefix.to_vec();
    frame.resize(4 + len, 0);
    s.read_exact(&mut frame[4..]).await.ok()?;
    herdr_client::wire::read_message(&mut std::io::Cursor::new(frame), MAX_FRAME_SIZE).ok()
}

async fn respond(s: &mut UnixStream, id: &str, result: serde_json::Value) {
    let data = serde_json::json!({"id": id, "result": result})
        .to_string()
        .into_bytes();
    send(
        s,
        &ServerMessage::ClientShellEndpointResponseChunk {
            boot_id: "boot".into(),
            request_id: id.into(),
            final_chunk: true,
            data,
        },
    )
    .await;
}

async fn respond_error(s: &mut UnixStream, id: &str, code: &str, message: &str) {
    let data = serde_json::json!({"id": id, "error": {"code": code, "message": message}})
        .to_string()
        .into_bytes();
    send(
        s,
        &ServerMessage::ClientShellEndpointResponseChunk {
            boot_id: "boot".into(),
            request_id: id.into(),
            final_chunk: true,
            data,
        },
    )
    .await;
}

/// One ClientShell connection: welcome and a snapshot focusing another tab;
/// `tab.focus` → snapshot revision 2 focusing the tab; the tab's surface
/// (projection 2, or the revision `surface.set` acknowledged) as `mode` says.
async fn serve_shell(
    mut s: UnixStream,
    mode: Surface,
    mut release: mpsc::UnboundedReceiver<()>,
    surface_sets: Arc<AtomicUsize>,
    focus_log: Arc<Mutex<Vec<String>>>,
    methods: Vec<String>,
    selection_log: Arc<Mutex<Vec<serde_json::Value>>>,
) {
    let Some(ClientMessage::EndpointControl { kind, .. }) = recv(&mut s).await else {
        return;
    };
    assert_eq!(kind, ENDPOINT_HELLO_KIND);
    let welcome = EndpointServerWelcome::compatible(methods);
    send(
        &mut s,
        &ServerMessage::EndpointControl {
            kind: ENDPOINT_WELCOME_KIND.into(),
            data: serde_json::to_string(&welcome).unwrap(),
        },
    )
    .await;
    send(&mut s, &shell_snapshot(1, "w1:t2")).await;
    let mut projection = 2;
    loop {
        tokio::select! {
            m = recv(&mut s) => match m {
                Some(ClientMessage::ClientShellEndpointRequest { request, .. }) => {
                    let req: serde_json::Value = serde_json::from_str(&request).unwrap();
                    let id = req["id"].as_str().unwrap().to_owned();
                    match req["method"].as_str().unwrap() {
                        "tab.focus" => {
                            respond(&mut s, &id, serde_json::json!({"type": "ok"})).await;
                            send(&mut s, &shell_snapshot(2, TAB)).await;
                        }
                        "client_shell.surface.set" => {
                            surface_sets.fetch_add(1, Ordering::SeqCst);
                            projection += 1;
                            respond(&mut s, &id, serde_json::json!({
                                "type": "client_shell_surface_set", "active": true,
                                "projection_revision": projection})).await;
                            if mode == Surface::OnSurfaceSet {
                                send(&mut s, &surface(projection)).await;
                            }
                        }
                        "pane.focus" => {
                            let pane = req["params"]["pane_id"].as_str().unwrap_or("").to_owned();
                            focus_log.lock().unwrap().push(format!("pane.focus {pane}"));
                            respond(&mut s, &id, serde_json::json!({"type": "ok"})).await;
                        }
                        // Herdr's answers: the text (here: the cells it
                        // was asked for), or its refusal of a stale
                        // revision / an unknown pane.
                        "pane.selection.read" => {
                            let p = req["params"].clone();
                            selection_log.lock().unwrap().push(p.clone());
                            if p["content_revision"] == 6 {
                                respond_error(&mut s, &id, "stale_content", "pane content changed").await;
                            } else if p["pane_id"] != PANE {
                                respond_error(&mut s, &id, "pane_not_found", "pane not found").await;
                            } else {
                                let text = format!("{}:{}-{}:{}", p["anchor"]["row"], p["anchor"]["col"],
                                    p["cursor"]["row"], p["cursor"]["col"]);
                                respond(&mut s, &id, serde_json::json!(
                                    {"type": "pane_selection", "pane_id": PANE, "text": text})).await;
                            }
                        }
                        other => panic!("unexpected endpoint method {other}"),
                    }
                }
                Some(ClientMessage::ClientShellFocus { focused }) => {
                    focus_log.lock().unwrap().push(format!("focus {focused}"));
                }
                Some(_) => {}
                None => return,
            },
            Some(()) = release.recv(), if matches!(mode, Surface::OnRelease | Surface::OnReleaseMouse | Surface::OnReleaseScrolled) => {
                let m = if mode == Surface::OnReleaseScrolled {
                    let scroll = PaneSurfaceScrollMetrics {
                        offset_from_bottom: 2,
                        max_offset_from_bottom: 10,
                        viewport_rows: u64::from(H),
                    };
                    surface_scrolled(projection, false, Some(scroll), 7)
                } else {
                    surface_with(projection, mode == Surface::OnReleaseMouse)
                };
                send(&mut s, &m).await;
            }
        }
    }
}

/// The fake's sockets: the JSON API answering `session.snapshot`, and the
/// ClientShell listener (not yet accepting).
fn listen() -> (tempfile::TempDir, SessionSockets, UnixListener) {
    let dir = tempfile::Builder::new()
        .prefix("ybv")
        .tempdir_in("/tmp")
        .unwrap();
    let sockets = SessionSockets {
        api: dir.path().join("api.sock"),
        client: dir.path().join("client.sock"),
    };
    let api = UnixListener::bind(&sockets.api).unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = api.accept().await {
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(req["method"], "session.snapshot");
                let resp = serde_json::json!({"id": req["id"], "result":
                    {"type": "session_snapshot", "snapshot": session_snapshot()}});
                w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
            });
        }
    });
    let shell = UnixListener::bind(&sockets.client).unwrap();
    (dir, sockets, shell)
}

/// A dark terminal's colours (#c5c8c6 on #1b1d22) in Herdr's packed cell
/// colours.
const DARK_FG: u32 = 0x02_c5_c8_c6;
const DARK_BG: u32 = 0x02_1b_1d_22;

/// The tab's surface as Herdr 0.9.5 draws it (observed with a second,
/// dark-themed client that attached and left): Herdr keeps a host theme per
/// connection and gives every pane its foreground connection's. While the
/// foreground connection has none, the panes keep the colours applied last
/// (the dark terminal's) and Herdr draws them as explicit colours; once it
/// has one, the panes' default colours are drawn as defaults.
fn surface_drawn(surface_revision: u64, themed: bool) -> ServerMessage {
    let ServerMessage::PaneSurface(mut s) = surface(2) else {
        unreachable!()
    };
    s.surface_revision = surface_revision;
    if !themed {
        for c in &mut s.frame.cells {
            c.fg = DARK_FG;
            c.bg = DARK_BG;
        }
    }
    ServerMessage::PaneSurface(s)
}

/// Herdr for the theme tests. Every connection (a view connects again after
/// its connection dropped) gets the welcome and a snapshot focusing another
/// tab; `tab.focus` makes it foreground: the snapshot focusing the tab and
/// the surface (`surface_drawn`). A background colour arriving while
/// foreground repaints. `drop` ends the current connection (Herdr
/// restarting). `log`: per connection (1, 2, …), the background colour
/// updates, `tab.focus` and `ClientShellFocus` (`focus`) in arrival order.
async fn serve_colours(
    shell: UnixListener,
    mut drop: mpsc::UnboundedReceiver<()>,
    log: Arc<Mutex<Vec<String>>>,
) {
    let mut n = 0;
    while let Ok((mut s, _)) = shell.accept().await {
        n += 1;
        let Some(ClientMessage::EndpointControl { .. }) = recv(&mut s).await else {
            return;
        };
        let welcome = EndpointServerWelcome::compatible(default_methods());
        send(
            &mut s,
            &ServerMessage::EndpointControl {
                kind: ENDPOINT_WELCOME_KIND.into(),
                data: serde_json::to_string(&welcome).unwrap(),
            },
        )
        .await;
        send(&mut s, &shell_snapshot(1, "w1:t2")).await;
        let (mut themed, mut foreground, mut revision) = (false, false, 1);
        loop {
            tokio::select! {
                m = recv(&mut s) => match m {
                    Some(ClientMessage::ClientShellHostTheme {
                        update: ClientHostThemeUpdate::DefaultColor {
                            kind: ClientHostDefaultColorKind::Background, ..
                        },
                    }) => {
                        log.lock().unwrap().push(format!("{n} background"));
                        themed = true;
                        if foreground {
                            revision += 1;
                            send(&mut s, &surface_drawn(revision, themed)).await;
                        }
                    }
                    Some(ClientMessage::ClientShellEndpointRequest { request, .. }) => {
                        let req: serde_json::Value = serde_json::from_str(&request).unwrap();
                        let id = req["id"].as_str().unwrap().to_owned();
                        assert_eq!(req["method"], "tab.focus", "{req}");
                        log.lock().unwrap().push(format!("{n} tab.focus"));
                        respond(&mut s, &id, serde_json::json!({"type": "ok"})).await;
                        send(&mut s, &shell_snapshot(2, TAB)).await;
                        foreground = true;
                        send(&mut s, &surface_drawn(revision, themed)).await;
                    }
                    Some(ClientMessage::ClientShellFocus { focused: true }) => {
                        log.lock().unwrap().push(format!("{n} focus"));
                    }
                    Some(_) => {}
                    None => break,
                },
                Some(()) = drop.recv() => break,
            }
        }
    }
}

impl Fake {
    /// A Herdr that draws by colours ([`serve_colours`]); `release` drops
    /// the current connection, `focus_log` is the colour log.
    async fn start_colours() -> Fake {
        let (dir, sockets, shell) = listen();
        let (release, drop) = mpsc::unbounded_channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn(serve_colours(shell, drop, log.clone()));
        Fake {
            _dir: dir,
            sockets,
            release,
            surface_sets: Arc::new(AtomicUsize::new(0)),
            focus_log: log,
            selection_log: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn start(mode: Surface) -> Fake {
        Fake::start_with(mode, default_methods()).await
    }

    /// A fake whose ClientShell welcome lists `methods`.
    async fn start_with(mode: Surface, methods: Vec<String>) -> Fake {
        let (dir, sockets, shell) = listen();
        let (release, release_rx) = mpsc::unbounded_channel();
        let surface_sets = Arc::new(AtomicUsize::new(0));
        let sets = surface_sets.clone();
        let focus_log = Arc::new(Mutex::new(Vec::new()));
        let log = focus_log.clone();
        let selection_log = Arc::new(Mutex::new(Vec::new()));
        let slog = selection_log.clone();
        tokio::spawn(async move {
            // One view, one connection.
            if let Ok((s, _)) = shell.accept().await {
                serve_shell(s, mode, release_rx, sets, log, methods, slog).await;
            }
        });
        Fake {
            _dir: dir,
            sockets,
            release,
            surface_sets,
            focus_log,
            selection_log,
        }
    }

    fn session(&self) -> Arc<Session> {
        let s = Session::new(SessionConfig {
            name: "default".into(),
            sockets: self.sockets.clone(),
            reconcile: Duration::from_secs(30),
        });
        s.set_online_for_test("e1");
        s
    }
}

/// Yahui's light terminal theme, as a client gives it.
fn light() -> Theme {
    Theme {
        appearance: "light".into(),
        foreground: "#24292f".into(),
        background: "#ffffff".into(),
        palette: vec!["#24292f".into(), "#b42318".into()],
    }
}

fn request() -> ViewRequest {
    ViewRequest {
        session: "default".into(),
        epoch: "e1".into(),
        target: ViewTarget::Tab(TAB.into()),
        cols: W,
        rows: H,
        terminals: Vec::new(),
        theme: light(),
        client_key: "k".into(),
    }
}

/// Items of `events` until `done` holds for one or `timeout` passes.
async fn until(
    events: &ViewEvents,
    timeout: Duration,
    mut done: impl FnMut(&ViewItem) -> bool,
) -> Vec<ViewItem> {
    let deadline = Instant::now() + timeout;
    let mut got = Vec::new();
    while Instant::now() < deadline {
        while let Some(item) = events.pop() {
            let stop = done(&item);
            got.push(item);
            if stop {
                return got;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    got
}

fn has_member(items: &[ViewItem]) -> bool {
    items.iter().any(
        |i| matches!(i, ViewItem::Members(m) if m.tab.as_deref() == Some(TAB) && m.contains(TERM)),
    )
}

fn has_frame(items: &[ViewItem]) -> bool {
    items
        .iter()
        .any(|i| matches!(i, ViewItem::Full(f) if f.terminal == TERM))
}

type Hook = Box<dyn Fn(&str)>;

thread_local! {
    /// Called with the message of every event emitted on this thread.
    static HOOK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

/// A process-wide subscriber (so no callsite's interest is cached as
/// "never" by a test that runs without one) that hands each event's message
/// to the emitting thread's [`HOOK`].
struct OnEvent;

/// Installs `hook` for this thread until the guard drops.
fn on_event(hook: impl Fn(&str) + 'static) -> impl Drop {
    static GLOBAL: std::sync::Once = std::sync::Once::new();
    GLOBAL.call_once(|| {
        tracing::subscriber::set_global_default(OnEvent).expect("no other global subscriber");
    });
    HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            HOOK.with(|h| *h.borrow_mut() = None);
        }
    }
    Guard
}

struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for OnEvent {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        let mut m = Message(String::new());
        e.record(&mut m);
        HOOK.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(&m.0);
            }
        });
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// The first surface of the tab arrives after `open` looked for it and
/// before the view's pump started watching the connection (here: while
/// `open` logs "terminal view opened", its last step before starting the
/// pump). The view must still show it: membership and a first frame.
#[test]
fn a_surface_arriving_while_the_view_opens_is_shown() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::OnRelease));
    let session = fake.session();
    let release = fake.release.clone();
    let landed = Arc::new(Notify::new());
    let fired = Arc::new(AtomicUsize::new(0));
    let fired2 = fired.clone();
    let (tx, events) = view_channel(ViewLimits::default(), landed);
    let handle = {
        // `open` runs on this thread (block_on); the connection's reader on
        // the runtime's workers.
        let _hook = on_event(move |message| {
            if message.contains("terminal view opened") {
                fired2.fetch_add(1, Ordering::SeqCst);
                release.send(()).unwrap();
                // Let the reader apply it.
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        rt.block_on(open(session, request(), tx)).expect("open")
    };
    assert_eq!(
        fired.load(Ordering::SeqCst),
        1,
        "the surface was released inside open"
    );
    assert!(
        handle.membership.members.is_empty(),
        "the surface was not there when open looked"
    );
    let items = rt.block_on(until(&events, Duration::from_secs(3), |_| false));
    assert!(
        has_member(&items) && has_frame(&items),
        "the view stayed silent: {items:?}"
    );
    assert_eq!(
        fake.surface_sets.load(Ordering::SeqCst),
        0,
        "no re-request needed"
    );
    rt.block_on(handle.control.close());
}

/// Herdr sends the tab's surface only once the view asks again for it:
/// the view re-sends surface interest when no member arrived in time.
#[test]
fn a_view_without_a_surface_asks_herdr_again() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::OnSurfaceSet));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    assert!(handle.membership.members.is_empty());
    let items = rt.block_on(until(&events, FIRST_MEMBER_WAIT * 2, |_| false));
    assert!(has_member(&items) && has_frame(&items), "{items:?}");
    assert!(
        !items.iter().any(|i| matches!(i, ViewItem::Closed { .. })),
        "{items:?}"
    );
    assert_eq!(fake.surface_sets.load(Ordering::SeqCst), 1);
    rt.block_on(handle.control.close());
}

/// Herdr never sends the tab's surface: the view does not stay silent, it
/// ends with a precise error after a bounded wait.
#[test]
fn a_view_that_never_gets_a_surface_ends_with_an_error() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::Never));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let started = Instant::now();
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    let items = rt.block_on(until(&events, FIRST_MEMBER_WAIT * 3, |i| {
        matches!(i, ViewItem::Closed { .. })
    }));
    let Some(ViewItem::Closed { code, message }) = items.last() else {
        panic!("the view stayed open and silent: {items:?}");
    };
    assert_eq!(code, "native_no_surface", "{message}");
    assert!(message.contains(TAB), "{message}");
    assert!(started.elapsed() >= FIRST_MEMBER_WAIT);
    assert!(!has_member(&items), "{items:?}");
    assert_eq!(
        fake.surface_sets.load(Ordering::SeqCst),
        1,
        "asked once more first"
    );
    drop(handle);
}

/// A focus that names a member terminal makes its pane Herdr's focused pane
/// (`pane.focus` as this client): Herdr draws the tab's one cursor in its
/// focused pane, so the pane the user works in must be it. A focus without
/// a terminal, or naming one outside the view, is the window focus only.
#[test]
fn a_focus_naming_a_terminal_focuses_its_pane() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::OnRelease));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    fake.release.send(()).unwrap();
    let items = rt.block_on(until(&events, Duration::from_secs(3), |_| false));
    assert!(has_member(&items), "{items:?}");
    let focus = |focused, terminal: Option<&str>| ViewInput::Focus {
        focused,
        terminal: terminal.map(str::to_owned),
    };
    rt.block_on(handle.control.input(focus(true, None))).unwrap();
    rt.block_on(handle.control.input(focus(true, Some(TERM)))).unwrap();
    rt.block_on(handle.control.input(focus(true, Some("term_elsewhere")))).unwrap();
    rt.block_on(handle.control.input(focus(false, Some(TERM)))).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        *fake.focus_log.lock().unwrap(),
        vec![
            "focus true".to_owned(),
            "focus true".to_owned(),
            format!("pane.focus {PANE}"),
            "focus true".to_owned(),
            "focus false".to_owned(),
        ]
    );
    rt.block_on(handle.control.close());
}

/// A program that reports the mouse is told to the client as an input mode
/// of its terminal (the client then sends clicks to it instead of selecting
/// locally); once, not with every frame.
#[test]
fn mouse_reporting_reaches_the_client_as_an_input_mode() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::OnReleaseMouse));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    fake.release.send(()).unwrap();
    let items = rt.block_on(until(&events, Duration::from_secs(3), |_| false));
    let modes: Vec<_> = items
        .iter()
        .filter_map(|i| match i {
            ViewItem::Effect(Effect::InputMode { terminal, mouse, .. }) => Some((terminal.clone(), *mouse)),
            _ => None,
        })
        .collect();
    assert!(has_frame(&items), "{items:?}");
    assert_eq!(modes, vec![(Some(TERM.to_owned()), Some(true))], "{items:?}");
    rt.block_on(handle.control.close());
}

fn read(row: u64, col: u16, to_row: u64, to_col: u16, revision: Option<u64>) -> SelectionRead {
    SelectionRead {
        terminal: TERM.into(),
        anchor: CellPoint { row, col },
        cursor: CellPoint { row: to_row, col: to_col },
        content_revision: revision,
    }
}

/// Herdr's welcome lists `pane.selection.read`: the view offers selection
/// reads, its frames say which absolute row their first row is (Herdr's
/// rows: the scrollback above the viewport) and the content revision, and
/// a read is Herdr's `pane.selection.read` for the terminal's pane with the
/// rows and revision as given. Herdr's refusals become `content_stale`.
#[test]
fn selection_reads_go_to_herdrs_pane_selection_read() {
    let rt = runtime();
    let mut methods = default_methods();
    methods.push(SELECTION_READ.into());
    let fake = rt.block_on(Fake::start_with(Surface::OnReleaseScrolled, methods));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    assert!(handle.read_selection);
    fake.release.send(()).unwrap();
    let items = rt.block_on(until(&events, Duration::from_secs(3), |i| matches!(i, ViewItem::Full(_))));
    let Some(ViewItem::Full(f)) = items.last() else {
        panic!("no frame: {items:?}")
    };
    assert_eq!(f.facts.top_row, Some(8), "10 rows of scrollback, scrolled back 2");
    assert_eq!(f.facts.content_revision, Some(7));
    let text = rt
        .block_on(handle.control.read_selection(read(9, 3, 8, 0, Some(7))))
        .unwrap();
    assert_eq!(text, "9:3-8:0");
    let e = rt
        .block_on(handle.control.read_selection(read(8, 0, 8, 1, Some(6))))
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::ContentStale);
    // A row past Herdr's u32 rows is not in its buffer; nothing is asked.
    let e = rt
        .block_on(handle.control.read_selection(read(u64::from(u32::MAX) + 1, 0, 0, 0, None)))
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::ContentStale);
    // A terminal not in the view.
    let mut elsewhere = read(8, 0, 8, 1, None);
    elsewhere.terminal = "term_elsewhere".into();
    let e = rt.block_on(handle.control.read_selection(elsewhere)).unwrap_err();
    assert_eq!(e.code, ApiErrorCode::TargetStale);
    let log = fake.selection_log.lock().unwrap().clone();
    assert_eq!(
        log,
        vec![
            serde_json::json!({"pane_id": PANE, "anchor": {"row": 9, "col": 3},
                               "cursor": {"row": 8, "col": 0}, "content_revision": 7}),
            serde_json::json!({"pane_id": PANE, "anchor": {"row": 8, "col": 0},
                               "cursor": {"row": 8, "col": 1}, "content_revision": 6}),
        ]
    );
    rt.block_on(handle.control.close());
}

/// A Herdr whose welcome does not list `pane.selection.read` (an older
/// one): the view does not offer selection reads and refuses one without
/// asking Herdr.
#[test]
fn without_pane_selection_read_the_view_offers_no_selection_reads() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start(Surface::OnRelease));
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    assert!(!handle.read_selection);
    fake.release.send(()).unwrap();
    let items = rt.block_on(until(&events, Duration::from_secs(3), |i| matches!(i, ViewItem::Full(_))));
    assert!(has_frame(&items), "{items:?}");
    let e = rt
        .block_on(handle.control.read_selection(read(0, 0, 0, 1, None)))
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::CapabilityUnavailable);
    assert!(fake.selection_log.lock().unwrap().is_empty());
    rt.block_on(handle.control.close());
}

fn has_dark(data: &[u8]) -> bool {
    let s = String::from_utf8_lossy(data);
    s.contains("48;2;27;29;34") || s.contains("48:2:27:29:34")
}

/// Frames of the view's terminal until `timeout`: whether each one is drawn
/// in the dark terminal's explicit colours.
fn dark_frames(rt: &tokio::runtime::Runtime, events: &ViewEvents, timeout: Duration) -> Vec<bool> {
    rt.block_on(until(events, timeout, |_| false))
        .iter()
        .filter_map(|i| match i {
            ViewItem::Full(f) if f.terminal == TERM => Some(has_dark(&f.data)),
            _ => None,
        })
        .collect()
}

/// A light view is opened while Herdr's panes hold a dark terminal's
/// colours. The open's theme is on the view's connection before anything
/// brings it to the front (`tab.focus`, the client's focus), so every frame
/// is drawn with the view's own default colours.
#[test]
fn an_opened_view_has_its_theme_before_it_comes_to_the_front() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start_colours());
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    rt.block_on(handle.control.input(ViewInput::Focus {
        focused: true,
        terminal: None,
    }))
    .unwrap();
    let frames = dark_frames(&rt, &events, Duration::from_secs(1));
    assert!(
        !frames.is_empty() && !frames.contains(&true),
        "the opened view drew the dark terminal's colours (frames, dark: {frames:?})"
    );
    assert_eq!(
        *fake.focus_log.lock().unwrap(),
        ["1 background", "1 tab.focus", "1 focus"],
    );
    rt.block_on(handle.control.close());
}

/// A light view; Herdr's panes hold a dark terminal's colours. The view's
/// connection drops (Herdr restarted) and the view connects again: the new
/// connection must carry the view's theme before `tab.focus` makes it
/// foreground, so its frames are drawn with the view's own default colours,
/// not the dark terminal's as explicit colours.
#[test]
fn a_reconnected_view_keeps_its_theme() {
    let rt = runtime();
    let fake = rt.block_on(Fake::start_colours());
    let (tx, events) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
    let handle = rt
        .block_on(open(fake.session(), request(), tx))
        .expect("open");
    let items = rt.block_on(until(&events, Duration::from_secs(3), |i| {
        matches!(i, ViewItem::Full(f) if f.terminal == TERM && !has_dark(&f.data))
    }));
    assert!(
        matches!(items.last(), Some(ViewItem::Full(f)) if !has_dark(&f.data)),
        "the theme did not reach the first connection: {items:?}"
    );
    fake.release.send(()).unwrap();
    let items = rt.block_on(until(&events, Duration::from_secs(5), |i| {
        matches!(i, ViewItem::Connected)
    }));
    assert!(
        matches!(items.last(), Some(ViewItem::Connected)),
        "no reconnection: {items:?}"
    );
    let frames = dark_frames(&rt, &events, Duration::from_secs(1));
    assert!(
        !frames.is_empty() && !frames.contains(&true),
        "the reconnected view drew the dark terminal's colours (frames, dark: {frames:?})"
    );
    assert_eq!(
        *fake.focus_log.lock().unwrap(),
        ["1 background", "1 tab.focus", "2 background", "2 tab.focus"],
    );
    rt.block_on(handle.control.close());
}
