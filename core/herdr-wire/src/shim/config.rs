//! Shim for herdr's `crate::config`.
//!
//! The real module (`src/config.rs` + `src/config/*`) depends on agent
//! detection (`crate::detect` -> `crate::pane` -> libghostty), sound playback
//! and the TUI. The protocol and API files name only the three enums below.
//! Their definitions must stay identical to upstream: `ToastHerdrPosition` is
//! a field of `ServerMessage` (bincode encodes the variant index) and of the
//! JSON API; `ConfigReloadStatus` is part of an API response.
//! `tests/shim_drift.rs` compares each one with the upstream source text.
//!
//! Upstream: src/config/model.rs (`ToastHerdrPosition`, `ConfigReloadStatus`),
//! src/config/keybinds.rs (`CustomCommandAction`).

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema, Default,
)]
#[serde(rename_all = "kebab-case")]
pub enum ToastHerdrPosition {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigReloadStatus {
    Applied,
    Partial,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomCommandAction {
    Shell,
    Pane,
    Popup,
    PluginAction,
}
