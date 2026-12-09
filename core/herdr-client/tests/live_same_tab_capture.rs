//! Diagnostic: two ClientShell connections on the SAME tab at different sizes
//! (A 100x30 non-controlling, B 80x24 controlling and typing). Every byte
//! Herdr sends to A is recorded by a socket proxy before any of this crate's
//! decoding, and A's surface is rebuilt from those raw bytes independently of
//! the production path. After each trial three pictures of A's pane are
//! compared:
//!
//! - `herdr`: Herdr's own `pane.read` (visible, text) of the pane;
//! - `raw`: the surface rebuilt from the recorded messages;
//! - `prod`: what this crate's `ShellConnection` made of the same messages.
//!
//! `raw == prod` is asserted (this crate decodes what Herdr sent). Whether
//! `raw` lacks rows `herdr` has is counted and printed: when it does, Herdr
//! sent A an incomplete picture. Run with
//! `HERDR_BIN=/path/to/herdr cargo test -p herdr-client --test
//! live_same_tab_capture -- --include-ignored --nocapture`; `HC_TRIALS`
//! (default 20) sets the number of trials and `HC_CAPTURE_DIR` keeps the raw
//! byte stream and the three pictures of each stale trial.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use herdr_client::shell::input::type_text;
use herdr_client::wire::api::schema::{ReadFormat, ReadSource, WorkspaceCreateParams};
use herdr_client::wire::surface::Decoder;
use herdr_client::wire::{PaneSurfaceFrame, ServerMessage, MAX_GRAPHICS_FRAME_SIZE};
use herdr_client::{ShellConnection, ShellOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

const WAIT: Duration = Duration::from_secs(15);

/// A Unix socket proxy in front of Herdr's client socket that records every
/// byte the server sends.
async fn recording_proxy(
    listen: std::path::PathBuf,
    upstream: std::path::PathBuf,
) -> Arc<Mutex<Vec<u8>>> {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let listener = UnixListener::bind(&listen).expect("bind proxy");
    let rec = recorded.clone();
    tokio::spawn(async move {
        let (client, _) = listener.accept().await.expect("accept");
        let server = UnixStream::connect(&upstream).await.expect("connect herdr");
        let (mut cr, mut cw) = client.into_split();
        let (mut sr, mut sw) = server.into_split();
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut cr, &mut sw).await;
        });
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = match sr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            rec.lock().unwrap().extend_from_slice(&buf[..n]);
            if cw.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    });
    recorded
}

/// Rebuilds the latest surface from raw server bytes: length-prefixed
/// frames, Herdr's own message decoding and optional-codec decoder
/// (upstream `surface_reuse::Decoder`), then full surfaces replace and patch
/// rows overwrite cells. Deliberately minimal and separate from
/// `herdr_client::shell` (no baseline checks: a patch that does not fit is
/// reported).
fn rebuild(bytes: &[u8], delta: bool, scroll: bool) -> (Option<PaneSurfaceFrame>, Vec<String>) {
    let mut decoder = Decoder::new(delta, scroll);
    let mut surface: Option<PaneSurfaceFrame> = None;
    let mut log = Vec::new();
    let mut at = 0;
    while at + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if at + 4 + len > bytes.len() {
            break;
        }
        let frame = &bytes[at..at + 4 + len];
        at += 4 + len;
        let message: ServerMessage = herdr_client::wire::read_message(
            &mut std::io::Cursor::new(frame),
            MAX_GRAPHICS_FRAME_SIZE,
        )
        .expect("decode");
        let message = decoder.decode(message).expect("surface codec");
        match message {
            ServerMessage::PaneSurface(s) => {
                log.push(format!(
                    "surface rev {} {}x{} panes {:?}",
                    s.surface_revision,
                    s.frame.width,
                    s.frame.height,
                    s.panes
                        .iter()
                        .map(|p| (p.content_revision, p.inner_rect))
                        .collect::<Vec<_>>()
                ));
                surface = Some(s);
            }
            ServerMessage::PaneSurfacePatch(p) => {
                let s = surface.as_mut().expect("patch before surface");
                log.push(format!(
                    "patch {}->{} rows {:?} panes {:?}",
                    p.base_surface_revision,
                    p.surface_revision,
                    p.rows.iter().map(|r| (r.y, r.x, r.cells.len())).collect::<Vec<_>>(),
                    p.panes.iter().map(|p| p.content_revision).collect::<Vec<_>>()
                ));
                assert_eq!(p.base_surface_revision, s.surface_revision, "patch base");
                for row in &p.rows {
                    let start = usize::from(row.y) * usize::from(s.frame.width) + usize::from(row.x);
                    s.frame.cells[start..start + row.cells.len()].clone_from_slice(&row.cells);
                }
                for pane in &p.panes {
                    if let Some(e) = s.panes.iter_mut().find(|e| e.pane_id == pane.pane_id) {
                        *e = pane.clone();
                    }
                }
                s.frame.cursor = p.cursor.clone();
                s.surface_revision = p.surface_revision;
            }
            _ => {}
        }
    }
    (surface, log)
}

/// The pane's inner rect of `surface` as trimmed text lines.
fn pane_lines(surface: &PaneSurfaceFrame, pane: &str) -> Vec<String> {
    let p = surface.panes.iter().find(|p| p.pane_id == pane).expect("pane");
    let r = p.inner_rect;
    (r.y..r.y + r.height)
        .map(|y| {
            let start = usize::from(y) * usize::from(surface.frame.width) + usize::from(r.x);
            surface.frame.cells[start..start + usize::from(r.width)]
                .iter()
                .map(|c| if c.symbol.is_empty() { " " } else { c.symbol.as_str() })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn frame_lines(frame: &herdr_client::PaneFrame) -> Vec<String> {
    screen(frame)
        .screen()
        .rows(0, frame.cols)
        .map(|r| r.trim_end().to_owned())
        .collect()
}

fn nonblank(lines: &[String]) -> Vec<String> {
    lines.iter().filter(|l| !l.is_empty()).cloned().collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn same_tab_noncontroller_raw_capture() {
    let trials: usize = std::env::var("HC_TRIALS").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let keep = std::env::var_os("HC_CAPTURE_DIR").map(std::path::PathBuf::from);
    // HC_A / HC_B: the two clients' sizes as COLSxROWS (default 100x30 and 80x24).
    let size = |var: &str, default: (u16, u16)| {
        std::env::var(var)
            .ok()
            .and_then(|v| {
                let (c, r) = v.split_once('x')?;
                Some((c.parse().ok()?, r.parse().ok()?))
            })
            .unwrap_or(default)
    };
    let (a_size, b_size) = (size("HC_A", (100, 30)), size("HC_B", (80, 24)));
    let server = TestServer::start().await;
    let (ws, tab, pane) = server
        .api()
        .workspace_create(WorkspaceCreateParams {
            source_workspace_id: None,
            cwd: Some(server.work().display().to_string()),
            focus: false,
            label: Some("capture".into()),
            env: Default::default(),
        })
        .await
        .expect("workspace.create");
    let (_ws, tab, pane) = (ws, tab.tab_id, pane.pane_id);

    let proxy = server.home().join("proxy.sock");
    let recorded = recording_proxy(proxy.clone(), server.sockets.client.clone()).await;
    let opts = |cols, rows| ShellOptions {
        cols,
        rows,
        ..ShellOptions::default()
    };
    let a = ShellConnection::connect(&proxy, opts(a_size.0, a_size.1)).await.expect("A");
    a.view_tab(&tab).await.unwrap();
    a.wait_frame(&pane, WAIT, |f| frame_lines(f).iter().any(|l| l.starts_with('$')))
        .await
        .expect("A prompt");

    let welcome = a.welcome().clone();
    let has = |c: &str| welcome.capabilities.iter().any(|x| x == c);
    let delta = has(herdr_client::wire::surface::DELTA_CAPABILITY);
    let scroll = has(herdr_client::wire::surface::SCROLL_CAPABILITY);
    let mut stale = 0;
    for n in 0..trials {
        // A types (claims the geometry). A new client B opens the tab (claims
        // it: the PTY shrinks) and types right away, as a second viewer in
        // an end-to-end check does; A is left non-controlling.
        a.send_input(&pane, type_text("clear\n")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let b = server.shell(b_size.0, b_size.1).await;
        b.view_tab(&tab).await.unwrap();
        b.wait_frame(&pane, WAIT, |_| true).await.expect("B frame");
        let cmd = format!(
            "echo \"SZ:$(stty size | tr ' ' x):E\"\"ND{n}\"; echo L2-{n}; echo L3-{n}; echo E\"ND-{n}\"\n"
        );
        b.send_input(&pane, type_text(&cmd)).await.unwrap();
        let end = format!("END-{n}");
        eventually(WAIT, "herdr shows the output", || async {
            let read = server
                .api()
                .pane_read(&pane, ReadSource::Visible, None, ReadFormat::Text, true)
                .await
                .ok()?;
            read.text.lines().any(|l| l.trim_end() == end).then_some(())
        })
        .await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        let read = server
            .api()
            .pane_read(&pane, ReadSource::Visible, None, ReadFormat::Text, true)
            .await
            .unwrap();
        let herdr: Vec<String> = read.text.lines().map(|l| l.trim_end().to_owned()).collect();
        let bytes = recorded.lock().unwrap().clone();
        let (surface, log) = rebuild(&bytes, delta, scroll);
        let surface = surface.expect("A got a surface");
        let raw = pane_lines(&surface, &pane);
        let prod_surface = a.surface().expect("prod surface");
        let prod = frame_lines(&a.latest_frame(&pane).expect("prod frame"));
        assert_eq!(
            prod_surface.frame, surface.frame,
            "trial {n}: production surface differs from the raw rebuild"
        );
        assert_eq!(nonblank(&prod), nonblank(&raw), "trial {n}: production frame vs raw rebuild");
        b.detach().await.unwrap();
        drop(b);
        let complete = nonblank(&raw) == nonblank(&herdr);
        let rev = surface.panes.iter().find(|p| p.pane_id == pane).unwrap().content_revision;
        // HC_LOG_GREP: count server log lines containing this text (for an
        // instrumented Herdr build).
        let grep = std::env::var("HC_LOG_GREP")
            .map(|g| {
                let log = std::fs::read_to_string(server.home().join(".config/herdr/herdr-server.log"))
                    .unwrap_or_default()
                    + &server.log();
                format!(" | server log lines with {g:?}: {}", log.lines().filter(|l| l.contains(&g)).count())
            })
            .unwrap_or_default();
        println!(
            "trial {n}: A (non-controller) {} | A pane content_revision {rev}{grep}",
            if complete { "complete" } else { "STALE" },
        );
        if !complete {
            stale += 1;
            println!("  herdr: {:?}\n  raw:   {:?}", nonblank(&herdr), nonblank(&raw));
            if let Some(dir) = &keep {
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(dir.join(format!("trial-{n}-a-server-bytes.bin")), &bytes).unwrap();
                std::fs::write(dir.join(format!("trial-{n}-a-messages.txt")), log.join("\n")).unwrap();
                std::fs::write(
                    dir.join(format!("trial-{n}-pictures.txt")),
                    format!(
                        "herdr pane.read (revision {}):\n{}\n\nraw rebuild (pane content_revision {rev}):\n{}\n\nproduction frame:\n{}\n",
                        read.revision,
                        herdr.join("\n"),
                        raw.join("\n"),
                        prod.join("\n")
                    ),
                )
                .unwrap();
            }
        }
    }
    println!("{stale} of {trials} trials: Herdr sent the non-controlling client an incomplete picture");
}
