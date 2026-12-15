//! Herdr's client protocol and JSON API types, compiled from the pinned
//! upstream sources in `third_party/upstream/herdr` (Apache-2.0).
//!
//! Herdr is a binary crate with no library target. Its protocol files refer
//! to the rest of the binary through absolute `crate::` paths, so this crate
//! recreates the module tree they expect: every module below is either the
//! upstream file itself (`#[path]`) or, where the upstream module would pull
//! in the TUI, PTY, libghostty or agent-detection code, a small shim in
//! `src/shim/` that declares only the items the protocol files name.
//! `tests/shim_drift.rs` checks every shim against the upstream source text.
//!
//! Nothing in this crate is a copy of upstream code.

// The upstream files carry their own `#[cfg(test)] mod tests`, which reach
// into the herdr binary (ghostty, PTY, app state) and cannot build here. A
// unit-test build of this library is therefore empty: `test = false` keeps
// it out of a plain `cargo test`, but `--lib` and `--all-targets` select it
// anyway. The crate's tests are in tests/, which build it without cfg(test).
#![cfg(not(test))]
#![allow(
    dead_code,
    unused_imports,
    unused_variables,
    unused_mut,
    unreachable_patterns,
    deprecated,
    private_interfaces,
    clippy::all
)]

// ---------------------------------------------------------------------------
// Upstream files, compiled as-is.
// ---------------------------------------------------------------------------

/// `src/protocol/` (wire.rs, endpoint.rs, surface_delta*, surface_reuse.rs,
/// surface_scroll.rs, render_ansi.rs).
#[path = "../../../third_party/upstream/herdr/src/protocol/mod.rs"]
pub mod protocol;

/// Herdr's JSON API: `src/api/schema.rs` and `src/api/schema/*.rs`. The rest
/// of upstream `src/api/` (socket server, client, event hub) is not compiled.
///
/// A `#[path]` on an inline module sets the directory its children are read
/// from, so `schema` is loaded as the ordinary (non-mod-rs) file it is
/// upstream and finds its own `schema/*.rs` children.
#[path = "../../../third_party/upstream/herdr/src/api"]
pub mod api {
    pub mod schema;
}

/// The subset of herdr's `src/input/mod.rs` that the protocol files use: the
/// key model (`model.rs`) and the key-sequence parser (`parse.rs`) that
/// `raw_input.rs` needs. Keybinding resolution, input leases and help text
/// (which need the configuration and UI modules) are left out.
#[path = "../../../third_party/upstream/herdr/src/input"]
pub mod input {
    mod model;
    mod parse;

    #[cfg(not(windows))]
    pub use model::ime_compatible_keyboard_enhancement_flags;
    pub use model::WindowsKeyRecord;
    pub use model::{
        host_modify_other_keys_mode, KeyIdentity, KeyboardProtocol, TerminalKey, TextCommit,
    };
    #[cfg(unix)]
    pub use model::{MouseProtocolEncoding, MouseProtocolMode};
    pub use parse::parse_terminal_key_sequence;
}

#[path = "../../../third_party/upstream/herdr/src/raw_input.rs"]
pub(crate) mod raw_input;

#[path = "../../../third_party/upstream/herdr/src/terminal_theme.rs"]
pub mod terminal_theme;

#[path = "../../../third_party/upstream/herdr/src/popup_size.rs"]
pub mod popup_size;

#[path = "../../../third_party/upstream/herdr/src/render_prof.rs"]
pub(crate) mod render_prof;

/// `server_version` in the endpoint welcome; `CARGO_PKG_VERSION` is this
/// crate's version here, not herdr's.
#[path = "../../../third_party/upstream/herdr/src/build_info.rs"]
pub(crate) mod build_info;

// ---------------------------------------------------------------------------
// Shims for modules whose upstream file drags in the application.
// ---------------------------------------------------------------------------

#[path = "shim/config.rs"]
pub mod config;

#[path = "shim/agent_resume.rs"]
pub mod agent_resume;

#[path = "shim/platform.rs"]
pub(crate) mod platform;

// ---------------------------------------------------------------------------
// Public surface for consumers.
// ---------------------------------------------------------------------------

pub use protocol::endpoint;
pub use protocol::*;

/// Herdr's own semantic-frame to ANSI encoder (`src/protocol/render_ansi.rs`).
/// Upstream declares the module `pub(crate)`; this is a thin forwarding
/// wrapper around its `BlitEncoder`.
pub mod ansi {
    use crate::protocol::render_ansi::BlitEncoder;
    use crate::protocol::FrameData;

    /// Encodes `frame` as a full redraw from a fresh upstream `BlitEncoder`
    /// (no previous frame): synchronized-output begin, cursor hidden, OSC 8
    /// reset, clear screen, every cell with its SGR, then the final cursor
    /// position, shape and visibility, synchronized-output end (and, on
    /// non-Windows targets, upstream's repeated IME cursor anchor).
    pub fn full_redraw(frame: &FrameData) -> Vec<u8> {
        BlitEncoder::new().encode(frame, true).bytes
    }
}

/// The optional surface codecs (`surface_reuse`, `surface_delta`,
/// `surface_scroll`). Upstream declares those modules and their items
/// `pub(crate)`, so they cannot be re-exported; these are thin forwarding
/// wrappers around the upstream functions.
pub mod surface {
    use crate::protocol::{
        surface_delta, surface_reuse, surface_scroll, CellData, PaneSurfaceFrame,
        PaneSurfacePatch, PaneSurfacePatchRow, ServerMessage,
    };

    pub const REUSE_CAPABILITY: &str = surface_reuse::CAPABILITY;
    pub const DELTA_CAPABILITY: &str = surface_delta::CAPABILITY;
    pub const SCROLL_CAPABILITY: &str = surface_scroll::CAPABILITY;
    pub const REUSE_KIND: &str = surface_reuse::MESSAGE_KIND;
    pub const DELTA_KIND: &str = surface_delta::MESSAGE_KIND;
    pub const SCROLL_KIND: &str = surface_scroll::MESSAGE_KIND;

    /// Connection-local decoder for the negotiated optional surface encodings
    /// (upstream `surface_reuse::Decoder`). Feed it every `ServerMessage` in
    /// order; it returns plain `PaneSurface` / `PaneSurfacePatch` messages and
    /// keeps the cell baseline those encodings are relative to.
    pub struct Decoder(surface_reuse::Decoder);

    impl Decoder {
        pub fn new(surface_delta: bool, surface_scroll: bool) -> Self {
            Self(surface_reuse::Decoder::new(surface_delta, surface_scroll))
        }

        pub fn decode(&mut self, message: ServerMessage) -> Result<ServerMessage, String> {
            self.0.decode(message)
        }
    }

    /// Server-side encoders, exposed so tests (and a fake server) can produce
    /// exactly what herdr would send.
    pub mod encode {
        use super::*;

        /// `endpoint.surface-reuse.v1`: `surface` without its cells.
        pub fn reuse(
            base_surface_revision: u64,
            surface: &mut PaneSurfaceFrame,
        ) -> serde_json::Result<Option<ServerMessage>> {
            surface_reuse::message(base_surface_revision, surface)
        }

        /// `endpoint.surface-delta.v1` for a full `PaneSurface` message,
        /// relative to the committed `last` surface.
        pub fn delta(
            last: &PaneSurfaceFrame,
            full: &mut ServerMessage,
        ) -> Result<Option<ServerMessage>, String> {
            surface_delta::message(last, full)
        }

        /// `endpoint.surface-scroll.v1` for `patch` against `last`.
        pub fn scroll(last: &PaneSurfaceFrame, patch: &PaneSurfacePatch) -> Option<ServerMessage> {
            surface_scroll::message(last, patch)
        }
    }

    /// Upstream `surface_delta::apply_rows`: copies patch rows into a
    /// row-major cell grid. Does no bounds checking (callers validate).
    pub fn apply_rows(cells: &mut [CellData], width: u16, rows: &[PaneSurfacePatchRow]) {
        surface_delta::apply_rows(cells, width, rows)
    }

    /// Error from [`apply_patch`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum PatchError {
        /// Different boot, projection or a revision that is not `base + 1`.
        Baseline,
        /// A row does not fit the frame.
        Bounds,
        /// Pane metadata for a pane the surface does not have.
        UnknownPane(String),
    }

    /// Applies a `PaneSurfacePatch` to the committed surface it was made
    /// against.
    ///
    /// NOT upstream code. Herdr's own logic lives on the client shell state
    /// (`src/client/shell/surface_patch.rs`: `ClientShellState::
    /// apply_pane_surface_patch` validates, private `apply_patch_to_surface`
    /// applies; the file is `use super::*` inside the TUI client and cannot be
    /// compiled on its own). This follows both step for step: baseline
    /// (boot, projection, base and next revision), no popup or graphics
    /// placements, unchanged pane geometry, every row inside a patched pane's
    /// inner rect or scrollbar, then rows, pane metadata, cursor, revision.
    /// It leaves out the TUI-only fallbacks (overlays, selection, copy mode).
    /// The surface is unchanged when this returns an error.
    pub fn apply_patch(
        surface: &mut PaneSurfaceFrame,
        patch: &PaneSurfacePatch,
    ) -> Result<(), PatchError> {
        if surface.boot_id != patch.boot_id
            || surface.projection_revision != patch.projection_revision
            || surface.surface_revision != patch.base_surface_revision
            || patch.surface_revision != surface.surface_revision.saturating_add(1)
            || surface.popup.is_some()
            || !surface.graphics.placements.is_empty()
            || !surface.graphics.retained_assets.is_empty()
        {
            return Err(PatchError::Baseline);
        }
        for updated in &patch.panes {
            let Some(existing) = surface.panes.iter().find(|p| p.pane_id == updated.pane_id) else {
                return Err(PatchError::UnknownPane(updated.pane_id.clone()));
            };
            if existing.rect != updated.rect
                || existing.inner_rect != updated.inner_rect
                || existing.focused != updated.focused
                || existing.pixel_width != updated.pixel_width
                || existing.pixel_height != updated.pixel_height
            {
                return Err(PatchError::Baseline);
            }
        }
        let frame = &surface.frame;
        for row in &patch.rows {
            let len = row.cells.len().min(u16::MAX as usize) as u16;
            let start = usize::from(row.y) * usize::from(frame.width) + usize::from(row.x);
            if row.x.saturating_add(len) > frame.width
                || row.y >= frame.height
                || start + row.cells.len() > frame.cells.len()
                || row.cells.is_empty()
            {
                return Err(PatchError::Bounds);
            }
            let inside = patch.panes.iter().any(|pane| {
                let r = pane.inner_rect;
                let terminal_row = row.x >= r.x
                    && row.y >= r.y
                    && row.y < r.y.saturating_add(r.height)
                    && row.x.saturating_add(len) <= r.x.saturating_add(r.width);
                let scrollbar = pane.scrollbar_rect.or_else(|| {
                    surface
                        .panes
                        .iter()
                        .find(|p| p.pane_id == pane.pane_id)
                        .and_then(|p| p.scrollbar_rect)
                });
                let scrollbar_row = scrollbar.is_some_and(|s| {
                    row.x == s.x
                        && row.y >= s.y
                        && row.y < s.y.saturating_add(s.height)
                        && row.cells.len() == usize::from(s.width)
                });
                terminal_row || scrollbar_row
            });
            if !inside {
                return Err(PatchError::Bounds);
            }
        }
        apply_rows(&mut surface.frame.cells, surface.frame.width, &patch.rows);
        for updated in &patch.panes {
            if let Some(existing) = surface.panes.iter_mut().find(|p| p.pane_id == updated.pane_id) {
                *existing = updated.clone();
            }
        }
        surface.frame.cursor = patch.cursor.clone();
        surface.surface_revision = patch.surface_revision;
        Ok(())
    }
}

