//! A client for herdr-core (`hc`).
//!
//! - [`types`]: every request/result type, generated at build time from the
//!   pinned `schema/hc.openrpc.json` (the API herdr-core promises to keep
//!   compatible), plus one [`Method`] marker per method in [`types::methods`].
//! - [`wire`], [`rpc`]: herdr-core's own `wire.rs` (framed mode) and
//!   `rpc.rs` (JSON-RPC envelopes and error kinds), compiled from the
//!   submodule with `#[path]`. Both depend only on std/tokio/serde.
//! - [`events`]: event notifications. The OpenRPC document does not describe
//!   them (schema/README.md does, in prose), so these are hand-written.
//! - [`client`]: a small async connection (plain or framed mode) over any
//!   byte stream: the core's Unix socket or `hc connect`'s stdin/stdout.
//!
//! Depending on the `herdr-core` crate itself is not possible without Zig:
//! its lib depends unconditionally on `ghostty-vt`, whose build script runs
//! `zig build` on the `vendor/ghostty` submodule
//! (herdr-core `crates/ghostty-vt/build.rs`). `scripts/zig-stub.sh` only
//! helps `cargo check`/clippy: linking fails on the empty archive it leaves.

/// Generated from `third_party/upstream/herdr-core/schema/hc.openrpc.json`.
#[allow(clippy::all, missing_docs, dead_code, unused_imports)]
pub mod types {
    include!(concat!(env!("OUT_DIR"), "/hc_types.rs"));
}

/// herdr-core `crates/herdr-core/src/wire.rs`: framed-mode encoding and the
/// core's flow-control constants. (Its `Conn`/`Outbox` are the core's
/// sender side and unused here.)
#[path = "../../../third_party/upstream/herdr-core/crates/herdr-core/src/wire.rs"]
#[allow(dead_code)]
pub mod wire;

/// herdr-core `crates/herdr-core/src/rpc.rs`: `RpcError` with stable kinds.
#[path = "../../../third_party/upstream/herdr-core/crates/herdr-core/src/rpc.rs"]
#[allow(dead_code, unused_imports, unused_macros)]
pub mod rpc;

pub mod client;
pub mod events;
pub mod paths;

pub use client::{Client, Error, Stream, StreamFrame};
pub use rpc::RpcError;

/// One API method: its name and the types of its params and result.
pub trait Method {
    const NAME: &'static str;
    type Params: serde::Serialize;
    type Result: serde::de::DeserializeOwned;
}
