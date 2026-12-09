//! Per-pane, independently decodable ANSI frames cut out of a ClientShell
//! tab surface.
//!
//! The cells are cropped to the pane's `inner_rect` (the terminal area,
//! without border or scrollbar) and encoded with Herdr's own encoder
//! (`herdr_wire::ansi::full_redraw`, upstream `render_ansi::BlitEncoder` with
//! no previous frame), so every frame is a full redraw that does not depend
//! on any earlier frame.

use herdr_wire::{
    CursorState, FrameData, PaneSurfaceFrame, PaneSurfacePane, PaneSurfaceScrollMetrics,
};

/// One pane's complete ANSI frame and the state Herdr reported for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneFrame {
    pub pane_id: String,
    /// Server boot that produced the surface.
    pub boot_id: String,
    /// Projection (snapshot) revision of the surface.
    pub projection_revision: u64,
    /// Surface revision this frame was cut from.
    pub surface_revision: u64,
    /// Herdr's per-pane content revision.
    pub content_revision: u64,
    /// Frame size in cells (the pane's inner rect).
    pub cols: u16,
    pub rows: u16,
    /// Cursor relative to the pane, when it is in this pane (the surface has
    /// one cursor, the focused pane's).
    pub cursor: Option<CursorState>,
    /// Whether Herdr reports this pane as the tab's focused pane.
    pub focused: bool,
    /// Pane modes reported by Herdr.
    pub mouse_reporting: bool,
    pub sgr_pixel_mouse: bool,
    pub alternate_screen_active: bool,
    pub scroll: Option<PaneSurfaceScrollMetrics>,
    /// Independently decodable ANSI bytes for a `cols` x `rows` terminal.
    pub ansi: Vec<u8>,
}

/// What a pane frame is rendered from; equal inputs give equal bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneRenderInput {
    pub(crate) frame: FrameData,
    pub(crate) pane: PaneSurfacePane,
}

/// Crops a pane's inner rect out of the tab grid. Cursor is kept (made
/// pane-relative) only when it lies inside this pane.
pub fn crop_pane(surface: &PaneSurfaceFrame, pane: &PaneSurfacePane) -> Option<FrameData> {
    let frame = &surface.frame;
    let r = pane.inner_rect;
    if r.width == 0
        || r.height == 0
        || u32::from(r.x) + u32::from(r.width) > u32::from(frame.width)
        || u32::from(r.y) + u32::from(r.height) > u32::from(frame.height)
        || frame.cells.len() != usize::from(frame.width) * usize::from(frame.height)
    {
        return None;
    }
    let mut cells = Vec::with_capacity(usize::from(r.width) * usize::from(r.height));
    for y in r.y..r.y + r.height {
        let start = usize::from(y) * usize::from(frame.width) + usize::from(r.x);
        cells.extend_from_slice(&frame.cells[start..start + usize::from(r.width)]);
    }
    let cursor = frame.cursor.as_ref().and_then(|c| {
        (c.x >= r.x && c.y >= r.y && c.x < r.x + r.width && c.y < r.y + r.height).then(|| {
            CursorState {
                x: c.x - r.x,
                y: c.y - r.y,
                visible: c.visible,
                shape: c.shape,
            }
        })
    });
    Some(FrameData {
        cells,
        width: r.width,
        height: r.height,
        cursor,
        // Cells keep their indices into the surface's hyperlink table.
        hyperlinks: frame.hyperlinks.clone(),
        graphics: Vec::new(),
    })
}

pub(crate) fn render_input(
    surface: &PaneSurfaceFrame,
    pane: &PaneSurfacePane,
) -> Option<PaneRenderInput> {
    let mut pane = pane.clone();
    // Content revision changes do not change the picture by themselves.
    pane.content_revision = 0;
    Some(PaneRenderInput {
        frame: crop_pane(surface, &pane)?,
        pane,
    })
}

pub(crate) fn render(
    surface: &PaneSurfaceFrame,
    pane: &PaneSurfacePane,
    input: &PaneRenderInput,
) -> PaneFrame {
    // Start from a known SGR state so the frame does not depend on what the
    // receiving terminal saw before.
    let mut ansi = b"\x1b[0m".to_vec();
    ansi.extend(herdr_wire::ansi::full_redraw(&input.frame));
    PaneFrame {
        pane_id: pane.pane_id.clone(),
        boot_id: surface.boot_id.clone(),
        projection_revision: surface.projection_revision,
        surface_revision: surface.surface_revision,
        content_revision: pane.content_revision,
        cols: input.frame.width,
        rows: input.frame.height,
        cursor: input.frame.cursor.clone(),
        focused: pane.focused,
        mouse_reporting: pane.mouse_reporting,
        sgr_pixel_mouse: pane.sgr_pixel_mouse,
        alternate_screen_active: pane.alternate_screen_active,
        scroll: pane.scroll,
        ansi,
    }
}

/// Renders every pane of `surface` (no caching).
pub fn pane_frames(surface: &PaneSurfaceFrame) -> Vec<PaneFrame> {
    surface
        .panes
        .iter()
        .filter_map(|pane| {
            let input = render_input(surface, pane)?;
            Some(render(surface, pane, &input))
        })
        .collect()
}
