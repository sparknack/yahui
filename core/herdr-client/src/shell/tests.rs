//! Receive-side state machine and frame rendering with synthetic messages.

use herdr_wire::endpoint::snapshot_message;
use herdr_wire::surface::PatchError;
use herdr_wire::{
    CellData, ClientShellSnapshot, CursorState, FrameData, PaneSurfaceFrame, PaneSurfacePane,
    PaneSurfacePatch, PaneSurfacePatchRow, ServerMessage, SurfaceGraphicsScene, SurfaceRect,
};

use super::frames::{crop_pane, pane_frames};
use super::state::{ResetReason, ShellEvent, ShellState};

pub(crate) fn cell(symbol: &str) -> CellData {
    CellData {
        symbol: symbol.into(),
        fg: 0,
        bg: 0,
        modifier: 0,
        skip: false,
        hyperlink: None,
    }
}

pub(crate) fn grid(rows: &[&str]) -> Vec<CellData> {
    rows.iter()
        .flat_map(|row| row.chars().map(|c| cell(&c.to_string())))
        .collect()
}

pub(crate) fn rect(x: u16, y: u16, width: u16, height: u16) -> SurfaceRect {
    SurfaceRect {
        x,
        y,
        width,
        height,
    }
}

pub(crate) fn pane(id: &str, inner: SurfaceRect, focused: bool) -> PaneSurfacePane {
    PaneSurfacePane {
        pane_id: id.into(),
        content_revision: 1,
        rect: inner,
        inner_rect: inner,
        scrollbar_rect: None,
        scroll: None,
        focused,
        mouse_reporting: false,
        sgr_pixel_mouse: false,
        alternate_screen_active: false,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// A 9x3 tab: pane `L` on columns 0..4, border at 4, pane `R` on 5..9.
pub(crate) fn split_surface(revision: u64, rows: &[&str]) -> PaneSurfaceFrame {
    PaneSurfaceFrame {
        boot_id: "boot-1".into(),
        projection_revision: 2,
        surface_revision: revision,
        frame: FrameData {
            cells: grid(rows),
            width: 9,
            height: 3,
            cursor: Some(CursorState {
                x: 6,
                y: 1,
                visible: true,
                shape: 0,
            }),
            hyperlinks: vec![],
            graphics: vec![],
        },
        panes: vec![
            pane("L", rect(0, 0, 4, 3), false),
            pane("R", rect(5, 0, 4, 3), true),
        ],
        splits: vec![],
        popup: None,
        graphics: SurfaceGraphicsScene::default(),
    }
}

pub(crate) fn snapshot(boot: &str, revision: u64) -> ClientShellSnapshot {
    ClientShellSnapshot {
        boot_id: boot.into(),
        revision,
        config_diagnostic: None,
        product_announcement: None,
        update_available: None,
        update_install_command: String::new(),
        server_keybindings_toml: None,
        latest_release_notes_available: false,
        integration_updates_available: false,
        worktree_directory: String::new(),
        release_notes: None,
        focused_workspace_id: Some("w1".into()),
        focused_tab_id: Some("w1:t1".into()),
        focused_pane_id: Some("R".into()),
        tab_bar_right: vec![],
        tab_bar_right_separator: String::new(),
        agent_view_label: None,
        agent_order: vec![],
        workspaces: vec![],
        tabs: vec![],
        panes: vec![],
        agents: vec![],
        commands: vec![],
    }
}

const ROWS: [&str; 3] = ["left│righ", "LLLL│RRRR", "    │    "];

fn screen(frame: &super::PaneFrame) -> vt100::Parser {
    let mut p = vt100::Parser::new(frame.rows, frame.cols, 0);
    p.process(&frame.ansi);
    p
}

fn row_text(frame: &super::PaneFrame, row: u16) -> String {
    let p = screen(frame);
    let text = p.screen().contents_between(row, 0, row, frame.cols);
    text.trim_end().to_owned()
}

#[test]
fn crop_takes_inner_rect_and_moves_cursor() {
    let s = split_surface(1, &ROWS);
    let left = crop_pane(&s, &s.panes[0]).unwrap();
    assert_eq!((left.width, left.height), (4, 3));
    assert_eq!(left.cells[0].symbol, "l");
    assert!(left.cursor.is_none(), "cursor is in the other pane");
    let right = crop_pane(&s, &s.panes[1]).unwrap();
    assert_eq!(right.cells[0].symbol, "r");
    assert_eq!(right.cursor.as_ref().map(|c| (c.x, c.y)), Some((1, 1)));
    // An inner rect outside the grid is refused.
    let mut bad = s.panes[1].clone();
    bad.inner_rect = rect(7, 0, 4, 3);
    assert!(crop_pane(&s, &bad).is_none());
}

#[test]
fn pane_frames_are_independent_ansi() {
    let s = split_surface(1, &ROWS);
    let frames = pane_frames(&s);
    assert_eq!(frames.len(), 2);
    let (l, r) = (&frames[0], &frames[1]);
    assert_eq!(row_text(l, 0), "left");
    assert_eq!(row_text(l, 1), "LLLL");
    assert_eq!(row_text(r, 0), "righ");
    assert_eq!(row_text(r, 1), "RRRR");
    // No border column leaks into either frame.
    assert!(!screen(l).screen().contents().contains('│'));
    // Cursor state is encoded.
    let p = screen(r);
    assert_eq!(p.screen().cursor_position(), (1, 1));
    assert!(!p.screen().hide_cursor());
    assert!(screen(l).screen().hide_cursor());
    // A frame decodes the same on a terminal that already showed garbage.
    let mut dirty = vt100::Parser::new(3, 4, 0);
    dirty.process(b"\x1b[31;44mXXXXXXXXXXXX");
    dirty.process(&r.ansi);
    assert_eq!(dirty.screen().contents(), screen(r).screen().contents());
    assert_eq!(
        dirty.screen().cell(2, 3).unwrap().bgcolor(),
        vt100::Color::Default
    );
}

#[test]
fn styles_and_wide_glyphs_render() {
    let mut s = split_surface(1, &ROWS);
    // Bold red "L" at (0,1); a wide glyph at (0,2) with its continuation cell.
    s.frame.cells[9].fg = 0x00_00_00_02;
    s.frame.cells[9].modifier = 1;
    s.frame.cells[18] = cell("界");
    s.frame.cells[19] = cell(" ");
    s.frame.cells[20] = cell("x");
    let l = &pane_frames(&s)[0];
    let p = screen(l);
    let c = p.screen().cell(1, 0).unwrap();
    assert!(c.bold());
    assert_eq!(c.fgcolor(), vt100::Color::Idx(1));
    assert_eq!(p.screen().cell(2, 0).unwrap().contents(), "界");
    assert!(p.screen().cell(2, 0).unwrap().is_wide());
    assert_eq!(p.screen().cell(2, 2).unwrap().contents(), "x");
}

/// The split surface with `link` in pane R's row 1 hyperlinked to `uri`,
/// rendered into pane frames (`L`, `R`).
fn linked_frames(uri: &str) -> Vec<super::PaneFrame> {
    let mut s = split_surface(1, &["abcd|wxyz", "efgh|link", "ijkl|mnop"]);
    for c in &mut s.frame.cells[9 + 5..9 + 9] {
        c.hyperlink = Some(0);
    }
    s.frame.hyperlinks = vec![uri.to_owned()];
    pane_frames(&s)
}

#[test]
fn hyperlinks_survive_the_crop_as_osc8() {
    let frames = linked_frames("https://example.com/a?b=1");
    let (l, r) = (&frames[0], &frames[1]);
    // R: the link opens right before `link` and closes once the run ends
    // (after the move to row 3, which is the same to a terminal).
    let ansi = String::from_utf8_lossy(&r.ansi);
    assert!(
        ansi.contains("\x1b]8;;https://example.com/a?b=1\x1b\\link\x1b[3;1H\x1b]8;;\x1b\\mnop"),
        "{ansi:?}"
    );
    assert_eq!(row_text(r, 1), "link");
    // L holds no hyperlinked cell: only empty OSC 8 (resets), no URI.
    let ansi = String::from_utf8_lossy(&l.ansi);
    assert!(!ansi.contains("example.com"), "{ansi:?}");
    for (at, _) in ansi.match_indices("\x1b]8;") {
        assert!(ansi[at..].starts_with("\x1b]8;;\x1b\\"), "{ansi:?}");
    }
}

#[test]
fn hyperlink_uris_lose_their_control_characters() {
    // An ST (ESC \) and a BEL would end the OSC early and print the rest.
    let frames = linked_frames("https://example.com/c\x1b\\d\x07e");
    let r = &frames[1];
    assert!(!r.ansi.contains(&0x07), "{:?}", String::from_utf8_lossy(&r.ansi));
    let ansi = String::from_utf8_lossy(&r.ansi);
    assert!(
        ansi.contains("\x1b]8;;https://example.com/c\\de\x1b\\link"),
        "{ansi:?}"
    );
    assert_eq!(row_text(r, 1), "link");
}

fn feed(state: &mut ShellState, message: ServerMessage) -> super::state::Changes {
    state.handle(message)
}

#[test]
fn snapshot_full_surface_and_patch() {
    let mut state = ShellState::new(false, false, false);
    let c = feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    assert_eq!(c.snapshot.unwrap().revision, 2);
    let c = feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(1, &ROWS)),
    );
    assert_eq!(c.frames.len(), 2);
    assert!(c.surface.is_some());

    // A patch touching only R re-renders only R.
    let mut updated = pane("R", rect(5, 0, 4, 3), true);
    updated.content_revision = 2;
    let patch = PaneSurfacePatch {
        boot_id: "boot-1".into(),
        projection_revision: 2,
        base_surface_revision: 1,
        surface_revision: 2,
        rows: vec![PaneSurfacePatchRow {
            x: 5,
            y: 2,
            cells: grid(&["$ ok"]),
        }],
        panes: vec![updated],
        cursor: Some(CursorState {
            x: 9 - 1,
            y: 2,
            visible: true,
            shape: 0,
        }),
    };
    let c = feed(&mut state, ServerMessage::PaneSurfacePatch(patch.clone()));
    assert!(c.events.is_empty(), "{:?}", c.events);
    assert_eq!(c.frames.len(), 1);
    assert_eq!(c.frames[0].pane_id, "R");
    assert_eq!(row_text(&c.frames[0], 2), "$ ok");
    assert_eq!(c.frames[0].surface_revision, 2);
    assert_eq!(state.surface().unwrap().surface_revision, 2);

    // Replaying it is a baseline error: reset, surface dropped.
    let c = feed(&mut state, ServerMessage::PaneSurfacePatch(patch.clone()));
    assert!(c.needs_full_surface);
    assert_eq!(
        c.events,
        vec![ShellEvent::Reset(ResetReason::PatchRejected(
            PatchError::Baseline
        ))]
    );
    assert!(matches!(c.surface, Some(None)));
    assert!(state.surface().is_none());
    // Further patches are ignored (no repeated resets) until a full surface.
    let c = feed(&mut state, ServerMessage::PaneSurfacePatch(patch));
    assert!(c.events.is_empty() && !c.needs_full_surface);
    let c = feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(5, &ROWS)),
    );
    assert_eq!(c.frames.len(), 2, "every pane re-renders after a reset");
}

#[test]
fn out_of_bounds_patch_resets() {
    let mut state = ShellState::new(false, false, false);
    feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(1, &ROWS)),
    );
    let patch = PaneSurfacePatch {
        boot_id: "boot-1".into(),
        projection_revision: 2,
        base_surface_revision: 1,
        surface_revision: 2,
        // Starts in L but the patch only declares R.
        rows: vec![PaneSurfacePatchRow {
            x: 0,
            y: 0,
            cells: grid(&["zz"]),
        }],
        panes: vec![pane("R", rect(5, 0, 4, 3), true)],
        cursor: None,
    };
    let c = feed(&mut state, ServerMessage::PaneSurfacePatch(patch));
    assert_eq!(
        c.events,
        vec![ShellEvent::Reset(ResetReason::PatchRejected(
            PatchError::Bounds
        ))]
    );
}

#[test]
fn stale_and_foreign_surfaces_are_ignored() {
    let mut state = ShellState::new(false, false, false);
    feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(4, &ROWS)),
    );
    // Older revision of the same projection.
    let c = feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(3, &ROWS)),
    );
    assert!(c.surface.is_none() && c.frames.is_empty());
    // Another boot than the snapshot's.
    let mut other = split_surface(9, &ROWS);
    other.boot_id = "boot-2".into();
    let c = feed(&mut state, ServerMessage::PaneSurface(other));
    assert!(c.surface.is_none());
    // An identical newer surface commits but renders nothing new.
    let c = feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(5, &ROWS)),
    );
    assert!(c.surface.is_some());
    assert!(c.frames.is_empty());
}

#[test]
fn boot_change_on_snapshot_resets() {
    let mut state = ShellState::new(false, false, false);
    feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(1, &ROWS)),
    );
    let c = feed(
        &mut state,
        snapshot_message(&snapshot("boot-2", 1)).unwrap(),
    );
    assert!(matches!(
        c.events.as_slice(),
        [ShellEvent::Reset(ResetReason::BootChanged { .. })]
    ));
    assert_eq!(state.snapshot().unwrap().boot_id, "boot-2");
}

#[test]
fn removed_panes_are_reported() {
    let mut state = ShellState::new(false, false, false);
    feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    feed(
        &mut state,
        ServerMessage::PaneSurface(split_surface(1, &ROWS)),
    );
    let mut single = split_surface(2, &ROWS);
    single.panes.truncate(1);
    let c = feed(&mut state, ServerMessage::PaneSurface(single));
    assert_eq!(c.removed_panes, vec!["R".to_string()]);
}

#[test]
fn optional_codecs_decode_through_upstream_decoder() {
    let mut state = ShellState::new(true, true, true);
    feed(
        &mut state,
        snapshot_message(&snapshot("boot-1", 2)).unwrap(),
    );
    let base = split_surface(1, &ROWS);
    feed(&mut state, ServerMessage::PaneSurface(base.clone()));
    let mut next = split_surface(2, &["left│righ", "LLLL│RXRR", "    │    "]);
    let mut full = ServerMessage::PaneSurface(next.clone());
    let delta = herdr_wire::surface::encode::delta(&base, &mut full)
        .unwrap()
        .expect("delta");
    let c = feed(&mut state, delta);
    assert_eq!(c.frames.len(), 1);
    assert_eq!(row_text(&c.frames[0], 1), "RXRR");
    // Reuse of an unchanged grid with a new projection.
    next.projection_revision = 3;
    next.surface_revision = 3;
    let reuse = herdr_wire::surface::encode::reuse(2, &mut next)
        .unwrap()
        .unwrap();
    let c = feed(&mut state, reuse);
    assert!(c.surface.is_some());
    assert_eq!(state.surface().unwrap().projection_revision, 3);
    // A delta against a baseline the decoder does not have resets.
    let mut stale = ServerMessage::PaneSurface(split_surface(9, &ROWS));
    let bogus = herdr_wire::surface::encode::delta(&split_surface(7, &ROWS), &mut stale)
        .unwrap()
        .expect("delta");
    let c = feed(&mut state, bogus);
    assert!(
        matches!(
            c.events.as_slice(),
            [ShellEvent::Reset(ResetReason::Decoder(_))]
        ),
        "{:?}",
        c.events
    );
}

#[test]
fn effects_and_modes_are_classified() {
    let mut state = ShellState::new(false, false, false);
    let c = feed(
        &mut state,
        ServerMessage::Clipboard {
            data: "aGk=".into(),
        },
    );
    assert_eq!(
        c.events,
        vec![ShellEvent::Clipboard {
            data: "aGk=".into()
        }]
    );
    let c = feed(
        &mut state,
        ServerMessage::MouseCapture {
            enabled: true,
            sgr_pixels: false,
        },
    );
    assert!(c.events.is_empty());
    assert_eq!(c.modes.unwrap().mouse_capture, Some((true, false)));
    let c = feed(
        &mut state,
        ServerMessage::EndpointControl {
            kind: herdr_wire::endpoint::HEALTH_PONG_KIND.into(),
            data: "p".into(),
        },
    );
    assert_eq!(c.events, vec![ShellEvent::HealthPong { data: "p".into() }]);
    let c = feed(
        &mut state,
        ServerMessage::ServerShutdown {
            reason: Some("bye".into()),
        },
    );
    assert_eq!(
        c.events,
        vec![ShellEvent::ServerShutdown {
            reason: Some("bye".into())
        }]
    );
}
