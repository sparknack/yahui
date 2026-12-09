//! The thin Yahui hub (architecture §2.4, §5.5, §5.6; docs/02-gateway/02.01).
//!
//! A hub authenticates client devices, knows which machines it can reach,
//! keeps one link to each machine's source through a stateless bridge and
//! routes requests by `machine_id` without translating them. It parses,
//! caches and journals nothing of the business data.
//!
//! Modules:
//! - [`store`]: private state (identity, self-signed certificate, the device
//!   registry of public keys, listening setting).
//! - [`tls`]: mutual TLS 1.3 by pinned keys (devices pin the hub's
//!   certificate; the hub checks each device's key against the registry).
//! - [`pairing`]: one-time pairing codes; [`owner`]: the owner's methods,
//!   the network listener and the dialable [`addresses`].
//! - [`discovery`]: machine providers (local, static file, Herdr endpoints, herdr-core).
//! - [`link`]: one link per machine: bridge process, hello, request/watch/command routing.
//! - [`client`]: one client connection: a pairing claim or a hello, dispatch.
//! - [`hub`]: the machine list with link state, routing, version gating.
//! - [`netdebug`]: Network Debug: `network.*` snapshots, watches and resets.
//! - [`trace`]: latency traces: hub timing, marks per connection, the `trace.submit` store.
//! - [`local`]: the owner's local socket (no pairing: the OS user is the proof).
//! - [`io`]: framing and the bounded per-client outbound queue.
//! - [`terminal`]: terminal views: routing records and the per-view queue
//!   that applies the slow-consumer rules on the hub → client hop.
//! - [`cli`]: `yahui-gateway hub run | device add|list|revoke | info`.
//!
//! Routing rules are documented in [`link`].

pub mod addresses;
pub mod budget;
pub mod cli;
pub mod client;
pub mod discovery;
pub mod hub;
pub mod io;
pub mod link;
pub mod local;
pub mod netdebug;
pub mod owner;
pub mod pairing;
pub mod store;
pub mod terminal;
pub mod tls;
pub mod trace;

pub use hub::{Hub, HubConfig};
