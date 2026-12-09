//! Async client for a Herdr server (official v0.9.5 protocols), as an
//! official Herdr client would talk to it:
//!
//! - [`session`]: where a named session's sockets are.
//! - [`api`]: the JSON API (`herdr.sock`), one request per connection, with
//!   Herdr's own request/response types.
//! - [`events`]: `events.subscribe` streams with a terminal item for
//!   `events_lost` and disconnects.
//! - [`shell`]: the ClientShell terminal connection on the client socket
//!   (`herdr-client.sock`, endpoint generation 1), producing complete per-pane
//!   ANSI frames and taking semantic input.
//!
//! The crate exposes Herdr's types (re-exported as [`wire`]) and makes no
//! policy decisions: it does not choose a foreground client, retry input, or
//! cache anything across reconnects.

pub mod api;
pub mod events;
pub mod session;
pub mod shell;

/// Herdr's protocol and API types (`herdr-wire`).
pub use herdr_wire as wire;

pub use api::{ApiClient, ApiError, CallObserver};
pub use events::{EventItem, EventStream, StreamEnd};
pub use session::SessionSockets;
pub use shell::{
    CloseReason, PaneFrame, ResetReason, ShellConnection, ShellError, ShellEvent, ShellModes,
    ShellOptions, ShellStats,
};
