//! ClientShell scenarios against a real Herdr server. Run with
//! `HERDR_BIN=/path/to/herdr cargo test -p herdr-client -- --include-ignored`.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use herdr_client::shell::input::{ctrl, key, type_text};
use herdr_client::wire::api::schema::{
    PaneSplitParams, SplitDirection, TabCreateParams, WorkspaceCreateParams,
};
use herdr_client::wire::ClientKeyCode;
use herdr_client::{CloseReason, PaneFrame, ShellConnection, ShellError, ShellEvent, ShellOptions};

const WAIT: Duration = Duration::from_secs(15);

fn lines(frame: &PaneFrame) -> Vec<String> {
    let parser = screen(frame);
    parser
        .screen()
        .rows(0, frame.cols)
        .map(|r| r.trim_end().to_owned())
        .collect()
}

async fn wait_lines(
    shell: &ShellConnection,
    pane: &str,
    what: &str,
    mut pred: impl FnMut(&[String]) -> bool,
) -> Arc<PaneFrame> {
    match shell.wait_frame(pane, WAIT, |f| pred(&lines(f))).await {
        Ok(frame) => frame,
        Err(e) => panic!(
            "{what}: {e}; last frame:\n{}",
            shell
                .latest_frame(pane)
                .map(|f| lines(&f).join("\n"))
                .unwrap_or_else(|| "<none>".into())
        ),
    }
}

/// Row index of the first line equal to `text`.
fn row_of(lines: &[String], text: &str) -> Option<usize> {
    lines.iter().position(|l| l == text)
}

async fn workspace(server: &TestServer, label: &str) -> (String, String, String) {
    let (ws, tab, pane) = server
        .api()
        .workspace_create(WorkspaceCreateParams {
            source_workspace_id: None,
            cwd: Some(server.work().display().to_string()),
            focus: false,
            label: Some(label.into()),
            env: Default::default(),
        })
        .await
        .expect("workspace.create");
    (ws.workspace_id, tab.tab_id, pane.pane_id)
}

/// A shell connection viewing `tab`, focused, with the shell prompt drawn.
async fn viewer(
    server: &TestServer,
    cols: u16,
    rows: u16,
    tab: &str,
    pane: &str,
) -> ShellConnection {
    let shell = server.shell(cols, rows).await;
    shell.view_tab(tab).await.expect("tab.focus via endpoint");
    shell.focus(true).await.unwrap();
    wait_lines(&shell, pane, "prompt", |l| {
        l.iter().any(|l| l.starts_with('$'))
    })
    .await;
    shell
}

async fn run(shell: &ShellConnection, pane: &str, command: &str) {
    shell
        .send_input(pane, type_text(&format!("{command}\n")))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn simple_commands_render_in_the_pane_frame() {
    let server = TestServer::start().await;
    for name in ["alpha.txt", "beta.txt", "gamma.md"] {
        std::fs::write(server.work().join(name), "").unwrap();
    }
    std::fs::write(server.work().join("known.txt"), "line one\nline two\n").unwrap();
    let (_ws, tab, pane) = workspace(&server, "simple").await;
    let shell = viewer(&server, 100, 30, &tab, &pane).await;

    // The welcome advertises the optional codecs this client also offered.
    assert!(shell
        .welcome()
        .methods
        .iter()
        .any(|m| m == "client_shell.surface.set"));

    run(&shell, &pane, "echo hello-yahui").await;
    let frame = wait_lines(&shell, &pane, "echo output", |l| {
        row_of(l, "hello-yahui").is_some()
    })
    .await;
    let l = lines(&frame);
    let command_row = l
        .iter()
        .position(|l| l.ends_with("echo hello-yahui"))
        .expect("command line");
    // Output starts at column 0 of the next row.
    assert_eq!(row_of(&l, "hello-yahui"), Some(command_row + 1), "{l:#?}");
    let parser = screen(&frame);
    assert_eq!(
        parser
            .screen()
            .cell(command_row as u16 + 1, 0)
            .unwrap()
            .contents(),
        "h"
    );
    assert_eq!((frame.cols, frame.rows), (frame.cols, 30));
    assert!(frame.focused);
    // The cursor sits on the new prompt line, below the output.
    let cursor = frame.cursor.clone().expect("cursor in focused pane");
    assert!(cursor.visible);
    assert_eq!(usize::from(cursor.y), command_row + 2);
    assert_eq!(parser.screen().cursor_position(), (cursor.y, cursor.x));

    run(&shell, &pane, "ls").await;
    wait_lines(&shell, &pane, "ls output", |l| {
        l.iter()
            .any(|l| l.contains("alpha.txt") && l.contains("beta.txt") && l.contains("gamma.md"))
    })
    .await;

    run(&shell, &pane, "cat known.txt").await;
    let frame = wait_lines(&shell, &pane, "cat output", |l| {
        row_of(l, "line two").is_some()
    })
    .await;
    let l = lines(&frame);
    let one = row_of(&l, "line one").expect("line one");
    assert_eq!(row_of(&l, "line two"), Some(one + 1));
    assert!(l[one - 1].ends_with("cat known.txt"));
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn vim_edits_a_file_through_semantic_keys() {
    let server = TestServer::start().await;
    let file = server.work().join("edit.txt");
    std::fs::write(&file, "first line\nsecond line\n").unwrap();
    let (_ws, tab, pane) = workspace(&server, "vim").await;
    let shell = viewer(&server, 100, 30, &tab, &pane).await;

    run(&shell, &pane, "vim -u NONE -N -n edit.txt").await;
    let frame = wait_lines(&shell, &pane, "vim screen", |l| {
        l.first().map(String::as_str) == Some("first line")
            && l.get(1).map(String::as_str) == Some("second line")
            && l.get(2).is_some_and(|l| l.starts_with('~'))
    })
    .await;
    assert!(
        frame.alternate_screen_active,
        "vim uses the alternate screen"
    );

    // Down arrow (semantic key), append, type, Ctrl-W deletes the last word.
    shell
        .send_input(&pane, vec![key(ClientKeyCode::Down)])
        .await
        .unwrap();
    shell
        .send_input(&pane, type_text("A appended XYZ"))
        .await
        .unwrap();
    wait_lines(&shell, &pane, "typed text", |l| {
        l.get(1).map(String::as_str) == Some("second line appended XYZ")
    })
    .await;
    shell.send_input(&pane, vec![ctrl('w')]).await.unwrap();
    wait_lines(&shell, &pane, "ctrl-w", |l| {
        l.get(1).map(String::as_str) == Some("second line appended")
    })
    .await;
    shell
        .send_input(&pane, vec![key(ClientKeyCode::Esc)])
        .await
        .unwrap();
    shell.send_input(&pane, type_text(":wq\n")).await.unwrap();

    // Back on the shell's normal screen and the file changed on disk.
    shell
        .wait_frame(&pane, WAIT, |f| !f.alternate_screen_active)
        .await
        .expect("vim exited");
    eventually(WAIT, "file written", || async {
        let text = std::fs::read_to_string(&file).ok()?;
        (text == "first line\nsecond line appended \n").then_some(())
    })
    .await;
}

fn stty_size(l: &[String]) -> Option<(u16, u16)> {
    // The line after the last `stty size` command.
    let row = l.iter().rposition(|l| l.ends_with("stty size"))?;
    let mut parts = l.get(row + 1)?.split_whitespace();
    let rows = parts.next()?.parse().ok()?;
    let cols = parts.next()?.parse().ok()?;
    Some((rows, cols))
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn resize_changes_pane_geometry_and_pty_size() {
    let server = TestServer::start().await;
    let (_ws, tab, pane) = workspace(&server, "resize").await;
    let shell = viewer(&server, 100, 30, &tab, &pane).await;

    run(&shell, &pane, "stty size").await;
    let frame = wait_lines(&shell, &pane, "stty 1", |l| stty_size(l).is_some()).await;
    let (rows, cols) = stty_size(&lines(&frame)).unwrap();
    assert_eq!(
        (rows, cols),
        (frame.rows, frame.cols),
        "PTY = pane inner rect"
    );
    assert_eq!(frame.rows, 30);
    let surface = shell.surface().unwrap();
    assert_eq!((surface.frame.width, surface.frame.height), (100, 30));

    shell.resize(120, 40).await.unwrap();
    let resized = shell
        .wait_frame(&pane, WAIT, |f| f.rows == 40)
        .await
        .expect("resized frame");
    assert!(resized.cols > cols);
    let surface = shell.surface().unwrap();
    assert_eq!((surface.frame.width, surface.frame.height), (120, 40));

    run(&shell, &pane, "stty size").await;
    let frame = wait_lines(&shell, &pane, "stty 2", |l| {
        stty_size(l) == Some((40, resized.cols))
    })
    .await;
    assert_eq!((frame.rows, frame.cols), (40, resized.cols));
    // The JSON API sees the same pane geometry.
    let snapshot = server.api().session_snapshot().await.unwrap();
    let layout = snapshot.layouts.iter().find(|l| l.tab_id == tab).unwrap();
    assert_eq!((layout.area.width, layout.area.height), (120, 40));

    // Shrinking works the same way.
    shell.resize(60, 20).await.unwrap();
    let small = shell
        .wait_frame(&pane, WAIT, |f| f.rows == 20)
        .await
        .unwrap();
    run(&shell, &pane, "stty size").await;
    wait_lines(&shell, &pane, "stty 3", |l| {
        stty_size(l) == Some((20, small.cols))
    })
    .await;
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn split_panes_have_independent_frames() {
    let server = TestServer::start().await;
    let (ws, tab, left) = workspace(&server, "split").await;
    let right = server
        .api()
        .pane_split(PaneSplitParams {
            workspace_id: Some(ws),
            target_pane_id: Some(left.clone()),
            direction: SplitDirection::Right,
            ratio: None,
            cwd: Some(server.work().display().to_string()),
            focus: false,
            right_click: Default::default(),
            env: Default::default(),
        })
        .await
        .unwrap()
        .pane_id;
    let shell = viewer(&server, 100, 30, &tab, &left).await;
    wait_lines(&shell, &right, "right prompt", |l| {
        l.iter().any(|l| l.starts_with('$'))
    })
    .await;
    assert_eq!(shell.visible_panes(), vec![left.clone(), right.clone()]);

    run(&shell, &left, "echo LEFT-ONLY").await;
    run(&shell, &right, "echo RIGHT-ONLY").await;
    let l = wait_lines(&shell, &left, "left", |l| row_of(l, "LEFT-ONLY").is_some()).await;
    let r = wait_lines(&shell, &right, "right", |l| {
        row_of(l, "RIGHT-ONLY").is_some()
    })
    .await;
    // Wait until each pane has both commands processed before comparing.
    let l = shell.latest_frame(&left).unwrap_or(l);
    let r = shell.latest_frame(&right).unwrap_or(r);
    let left_text = lines(&l).join("\n");
    let right_text = lines(&r).join("\n");
    assert!(!left_text.contains("RIGHT-ONLY"), "{left_text}");
    assert!(!right_text.contains("LEFT-ONLY"), "{right_text}");
    // The two frames together are narrower than the tab (border between).
    assert!(l.cols + r.cols < 100);
    // Split panes are drawn with borders: same height, inside the tab.
    assert_eq!(l.rows, r.rows);
    assert!(l.rows <= 30);
    // The pane rects do not overlap.
    let surface = shell.surface().unwrap();
    let rect = |id: &str| {
        surface
            .panes
            .iter()
            .find(|p| p.pane_id == id)
            .unwrap()
            .inner_rect
    };
    assert!(rect(&left).x + rect(&left).width <= rect(&right).x);
    // Only the focused pane carries the cursor.
    assert_eq!(l.focused, l.cursor.is_some());
    assert!(!(l.focused && r.focused));
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn two_clients_view_different_tabs() {
    let server = TestServer::start().await;
    let (ws, tab1, pane1) = workspace(&server, "two").await;
    let api = server.api();
    let (tab2, pane2) = api
        .tab_create(TabCreateParams {
            workspace_id: Some(ws.clone()),
            cwd: Some(server.work().display().to_string()),
            focus: false,
            label: Some("second".into()),
            env: Default::default(),
        })
        .await
        .unwrap();
    let (tab2, pane2) = (tab2.tab_id, pane2.pane_id);
    let (tab3, pane3) = api
        .tab_create(TabCreateParams {
            workspace_id: Some(ws.clone()),
            cwd: Some(server.work().display().to_string()),
            focus: false,
            label: Some("third".into()),
            env: Default::default(),
        })
        .await
        .unwrap();
    let (tab3, pane3) = (tab3.tab_id, pane3.pane_id);

    let a = viewer(&server, 100, 30, &tab1, &pane1).await;
    let b = viewer(&server, 80, 24, &tab2, &pane2).await;

    // Each client's surface is its own tab.
    let panes_of = |s: &ShellConnection| -> Vec<String> {
        s.surface()
            .map(|s| s.panes.iter().map(|p| p.pane_id.clone()).collect())
            .unwrap_or_default()
    };
    assert_eq!(panes_of(&a), vec![pane1.clone()]);
    assert_eq!(panes_of(&b), vec![pane2.clone()]);
    let sa = a.surface().unwrap();
    let sb = b.surface().unwrap();
    assert_eq!((sa.frame.width, sa.frame.height), (100, 30));
    assert_eq!((sb.frame.width, sb.frame.height), (80, 24));

    run(&a, &pane1, "echo AAA-marker; stty size").await;
    run(&b, &pane2, "echo BBB-marker; stty size").await;
    let fa = wait_lines(&a, &pane1, "A stty", |l| {
        l.iter().any(|l| l == "AAA-marker")
            && l.iter().any(|l| {
                l.split_whitespace().count() == 2
                    && l.split_whitespace().all(|p| p.parse::<u16>().is_ok())
            })
    })
    .await;
    let fb = wait_lines(&b, &pane2, "B stty", |l| {
        l.iter().any(|l| l == "BBB-marker")
            && l.iter().any(|l| {
                l.split_whitespace().count() == 2
                    && l.split_whitespace().all(|p| p.parse::<u16>().is_ok())
            })
    })
    .await;
    let size_line = |f: &PaneFrame| -> (u16, u16) {
        let l = lines(f);
        let row = l.iter().position(|l| l.ends_with("stty size")).unwrap();
        let mut p = l[row + 2].split_whitespace();
        (
            p.next().unwrap().parse().unwrap(),
            p.next().unwrap().parse().unwrap(),
        )
    };
    // Each tab's PTY follows the client viewing (and controlling) it.
    assert_eq!(size_line(&fa), (fa.rows, fa.cols));
    assert_eq!(size_line(&fb), (fb.rows, fb.cols));
    assert_eq!(fa.rows, 30);
    assert_eq!(fb.rows, 24);
    // B never received A's pane and vice versa.
    assert!(b.latest_frame(&pane1).is_none());
    assert!(a.latest_frame(&pane2).is_none());

    // B moves to tab 3 and focuses its pane; A still gets tab 1, live.
    b.view_tab(&tab3).await.unwrap();
    b.focus_pane(&pane3).await.unwrap();
    b.focus(true).await.unwrap();
    wait_lines(&b, &pane3, "B on tab 3", |l| {
        l.iter().any(|l| l.starts_with('$'))
    })
    .await;
    assert_eq!(panes_of(&b), vec![pane3.clone()]);
    run(&a, &pane1, "echo AAA-after").await;
    wait_lines(&a, &pane1, "A still live", |l| {
        row_of(l, "AAA-after").is_some()
    })
    .await;
    assert_eq!(panes_of(&a), vec![pane1.clone()]);
    assert!(a.latest_frame(&pane3).is_none());
    // A's own snapshot still has A's view on tab 1.
    let snap = a.snapshot().unwrap();
    assert_eq!(
        snap.focused_tab_id.as_deref(),
        Some(tab1.as_str()),
        "{snap:?}"
    );
    let snap_b = b.snapshot().unwrap();
    assert_eq!(snap_b.focused_tab_id.as_deref(), Some(tab3.as_str()));
    // Input for a pane outside the client's view is dropped by Herdr.
    b.send_input(&pane1, type_text("echo FROM-B\n"))
        .await
        .unwrap();
    run(&a, &pane1, "echo A-SYNC").await;
    let fa = wait_lines(&a, &pane1, "A sync", |l| row_of(l, "A-SYNC").is_some()).await;
    assert!(!lines(&fa).iter().any(|l| l.contains("FROM-B")));
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn reconnect_gets_full_state_and_boot_id_tracks_server_restart() {
    let mut server = TestServer::start().await;
    let (_ws, tab, pane) = workspace(&server, "reconnect").await;
    let first = viewer(&server, 100, 30, &tab, &pane).await;
    let boot = first.snapshot().unwrap().boot_id.clone();
    run(&first, &pane, "echo before-reconnect").await;
    wait_lines(&first, &pane, "before", |l| {
        row_of(l, "before-reconnect").is_some()
    })
    .await;
    first.detach().await.unwrap();
    drop(first);

    let second = server.shell(100, 30).await;
    let stats = second.stats();
    assert_eq!(
        stats
            .first_kinds
            .iter()
            .filter(|k| k.as_str() == "shell.snapshot.v1")
            .count(),
        1
    );
    second.view_tab(&tab).await.unwrap();
    let frame = wait_lines(&second, &pane, "state after reconnect", |l| {
        row_of(l, "before-reconnect").is_some()
    })
    .await;
    assert!(frame.focused);
    let stats = second.stats();
    // First data: the snapshot, then a full surface (never a patch first).
    let first_surface = stats
        .first_kinds
        .iter()
        .position(|k| k.contains("Surface") || k.contains("surface"))
        .expect("a surface");
    let first_snapshot = stats
        .first_kinds
        .iter()
        .position(|k| k == "shell.snapshot.v1")
        .unwrap();
    assert!(first_snapshot < first_surface, "{stats:?}");
    assert_eq!(stats.first_kinds[first_surface], "PaneSurface", "{stats:?}");
    assert_eq!(stats.resets, 0, "{stats:?}");
    assert_eq!(second.snapshot().unwrap().boot_id, boot);

    // Server restart: the connection ends, the new boot differs.
    server.restart().await;
    let reason = tokio::time::timeout(WAIT, second.closed())
        .await
        .expect("closed");
    assert!(
        matches!(reason, CloseReason::ServerShutdown(_)),
        "{reason:?}"
    );
    let third = server.shell(100, 30).await;
    assert_ne!(third.snapshot().unwrap().boot_id, boot);
    // The old connection stays closed; nothing is retried or replayed on it.
    assert!(matches!(
        second.view_tab(&tab).await,
        Err(ShellError::Closed(_))
    ));
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn inactive_surface_gets_snapshots_only_until_activated() {
    let server = TestServer::start().await;
    let (_ws, tab, pane) = workspace(&server, "inactive").await;
    let shell = server
        .shell_with(ShellOptions {
            cols: 100,
            rows: 30,
            surface_active: false,
            ..ShellOptions::default()
        })
        .await;
    assert!(shell.snapshot().is_some());
    // Herdr refuses navigation from an inactive connection.
    match shell.view_tab(&tab).await {
        Err(ShellError::Endpoint { code, .. }) => assert_eq!(code, "surface_inactive"),
        other => panic!("expected surface_inactive, got {other:?}"),
    }
    assert!(shell.surface().is_none());
    let floor = shell.set_surface_active(true).await.unwrap();
    assert!(floor >= 1);
    shell.view_tab(&tab).await.unwrap();
    shell.wait_frame(&pane, WAIT, |_| true).await.unwrap();
    let stats = shell.stats();
    let first_surface = stats.first_kinds.iter().position(|k| k == "PaneSurface");
    assert!(first_surface.is_some(), "{stats:?}");

    // Health ping is answered by Herdr.
    shell.ping("probe-1").await.unwrap();
    let pong = tokio::time::timeout(WAIT, async {
        loop {
            match shell.next_event().await {
                Some(ShellEvent::HealthPong { data }) => return data,
                Some(_) => continue,
                None => panic!("closed"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(pong, "probe-1");

    // Turning interest off again: Herdr drops this connection's input.
    shell.set_surface_active(false).await.unwrap();
    shell
        .send_input(&pane, type_text("echo FROM-INACTIVE\n"))
        .await
        .unwrap();
    // Ordering marker through the JSON API, sent after the dropped input.
    let api = server.api();
    api.pane_send_input(&pane, "echo SYNC-MARK", &["Enter"])
        .await
        .unwrap();
    let text = eventually(WAIT, "marker", || async {
        let read = api
            .pane_read(
                &pane,
                herdr_client::wire::api::schema::ReadSource::Visible,
                None,
                Default::default(),
                true,
            )
            .await
            .ok()?;
        read.text
            .lines()
            .any(|l| l.trim_end() == "SYNC-MARK")
            .then_some(read.text)
    })
    .await;
    assert!(!text.contains("FROM-INACTIVE"), "{text}");
}

/// PTY rows/cols of a pane's shell, read from its terminal device.
async fn pty_size(server: &TestServer, pane: &str) -> Option<(u16, u16)> {
    let pid = server.api().pane_process_info(pane).await.ok()?.shell_pid?;
    let tty = std::fs::File::open(tty_of(pid as u32)?).ok()?;
    let out = std::process::Command::new("stty")
        .arg("size")
        .stdin(tty)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.split_whitespace();
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

async fn wait_pty(server: &TestServer, pane: &str, want: (u16, u16), what: &str) {
    eventually(WAIT, what, || async {
        (pty_size(server, pane).await == Some(want)).then_some(())
    })
    .await;
}

/// Upstream geometry rules for two clients on the SAME tab (documents Herdr's
/// behaviour; this crate adds no policy): the client that last navigated to or
/// typed into the tab controls its PTY size; a lone client sizes every tab;
/// when the controller leaves, a remaining viewer takes over.
#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn same_tab_geometry_follows_the_controlling_client() {
    let server = TestServer::start().await;
    let (ws, tab, pane) = workspace(&server, "geometry").await;
    let (_, other_pane) = server
        .api()
        .tab_create(TabCreateParams {
            workspace_id: Some(ws),
            cwd: None,
            focus: false,
            label: None,
            env: Default::default(),
        })
        .await
        .unwrap();
    let a = viewer(&server, 100, 30, &tab, &pane).await;
    let a_cols = a.latest_frame(&pane).unwrap().cols;
    wait_pty(&server, &pane, (30, a_cols), "A controls").await;
    // A lone client sizes tabs it does not view too.
    wait_pty(
        &server,
        &other_pane.pane_id,
        (30, a_cols),
        "lone client sizes all tabs",
    )
    .await;

    // B navigates to the same tab: B becomes controller; A keeps its own
    // surface size.
    let b = server.shell(80, 24).await;
    b.view_tab(&tab).await.unwrap();
    let b_cols = b.wait_frame(&pane, WAIT, |_| true).await.unwrap().cols;
    wait_pty(&server, &pane, (24, b_cols), "B controls after tab.focus").await;
    assert_eq!(a.latest_frame(&pane).unwrap().rows, 30);

    // A types into the pane: interaction claims the geometry back.
    run(&a, &pane, "true").await;
    wait_pty(&server, &pane, (30, a_cols), "A controls after input").await;

    // A leaves: the remaining viewer takes over.
    a.detach().await.unwrap();
    drop(a);
    wait_pty(&server, &pane, (24, b_cols), "B controls after A left").await;
}

/// Connecting a ClientShell (even with surface interest off) makes Herdr
/// create a default workspace on an empty server (upstream
/// src/server/headless.rs `ensure_default_workspace` on `ClientShellConnected`).
#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn connecting_to_an_empty_server_creates_a_workspace() {
    let server = TestServer::start().await;
    assert!(server
        .api()
        .session_snapshot()
        .await
        .unwrap()
        .workspaces
        .is_empty());
    let shell = server
        .shell_with(ShellOptions {
            surface_active: false,
            ..ShellOptions::default()
        })
        .await;
    assert_eq!(shell.snapshot().unwrap().workspaces.len(), 1);
    assert_eq!(
        server
            .api()
            .session_snapshot()
            .await
            .unwrap()
            .workspaces
            .len(),
        1
    );
}

/// The terminal device of a process (`ps -o tty=`: `pts/3` on Linux,
/// `ttys003` on macOS; there is no /proc on macOS).
fn tty_of(pid: u32) -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("ps")
        .args(["-o", "tty=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty() && name != "?" && name != "??")
        .then(|| std::path::PathBuf::from("/dev").join(name))
}
