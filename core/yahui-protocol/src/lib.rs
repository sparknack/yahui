//! Yahui wire protocol: the shared types of the catalog and terminal
//! protocols, plus the transport pieces both use.
//!
//! - [`frame`]: 4-byte big-endian length + UTF-8 JSON framing, 4 MiB limit.
//! - [`jsonrpc`]: JSON-RPC 2.0 envelope; [`error`]: business errors (§11.1).
//! - [`version`]: `session.hello` and per-protocol version negotiation (§5.6).
//! - [`hub`]: the machine list (`machines.watch`).
//! - [`catalog`]: catalog model, transport and a validated [`catalog::CatalogState`].
//! - [`command`]: `command.submit`/`command.get` and typed management commands.
//! - [`terminal`]: `terminal.view.*` messages, events and semantic input.
//! - [`methods`]: method names and typed request/notification dispatch.
//! - [`pairing`]: the pairing payload (QR code / pasted text) and the
//!   device-registry methods of the owner's hub (docs/02-gateway/02.07).
//! - [`network`]: Network Debug: traffic purposes, always-on meters, snapshots.
//! - [`files`]: read-only file browsing (`files.*`).
//! - [`git`]: read-only Git changes (`git.*`, versions of `files.read`).
//! - [`forward`]: TCP connections to a machine's loopback ports carried as
//!   binary stream frames (`forward.*`; the stream end under feature `tokio`).
//! - [`attachment`]: files and images for a prompt (`attachment.*`): uploads
//!   over stream frames and same-machine references.
//! - [`groups`]: Workspace Groups kept in a machine's source (`groups.*`).
//! - [`agent`]: the agent session protocol (timeline items, requests, live
//!   state, intents) and its client-side reducer.
//! - [`account_usage`]: the agents' account usage read by tokscale on one
//!   chosen machine per agent (`account_usage.*`).
//! - [`trace`]: latency traces: the trace id on requests, the servers'
//!   timing on responses and marks on pushes, the record a device sends.
//!
//! Forward compatibility: unknown fields are ignored (catalog entities keep
//! them in `extra`), open vocabularies decode unknown words to `Unknown`, and
//! unknown notification/event types decode to `Unknown` with their raw JSON.

mod macros;

pub mod account_usage;
pub mod agent;
pub mod attachment;
pub mod catalog;
pub mod command;
pub mod error;
pub mod files;
pub mod forward;
pub mod frame;
pub mod git;
pub mod groups;
pub mod hub;
pub mod ids;
pub mod jsonrpc;
pub mod methods;
pub mod network;
pub mod pairing;
pub mod resources;
pub mod terminal;
pub mod trace;
pub mod version;

pub use error::{ApiError, ApiErrorCode, Retry};
pub use groups::GroupId;
pub use ids::*;
