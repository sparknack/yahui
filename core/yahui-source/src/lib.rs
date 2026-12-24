//! The Yahui source daemon (architecture §2.4, §9.1; docs/02-gateway/02.01).
//!
//! One long-lived source runs per user account per host. It owns the
//! machine's identity, derives every public ID, publishes the machine's
//! catalog with its own revisions, keeps the command journal and speaks the
//! Yahui protocols itself over a private local socket. A hub reaches it
//! through a stateless SSH bridge (see the `yahui-gateway` binary).
//!
//! Modules, bottom-up:
//! - [`time`]: RFC 3339 UTC timestamps.
//! - [`store`]: the private state store (machine identity, ID key, journal dir).
//! - [`ids`]: keyed, deterministic ID derivation.
//! - [`backend`]: the [`backend::Backend`] trait a runtime provider implements.
//! - [`agent`]: chat bindings, conversation watches, history and content reads.
//! - [`launch`]: starting an agent in a terminal's shell (installed agents,
//!   the adapters' launch boundary, a launch's state over time).
//! - [`attachment`]: the machine's attachment store (`attachment.*`).
//! - [`files`]: read-only file browsing of workspace roots and message links.
//! - [`git`]: read-only Git changes of workspace roots (status, patches, versions).
//! - [`real_git`]: whether `git` is a real git, not the macOS stub that
//!   asks to install the developer tools; shared by every caller of `git`.
//! - [`forward`]: TCP connections to this machine's loopback ports (`forward.*`).
//! - [`groups`]: the machine's Workspace Groups store (`groups.*`).
//! - [`mutes`]: the machine's tab and terminal mutes (`tab.mute`,
//!   `terminal.mute`), published with the catalog.
//! - [`seen`]: the machine's seen marks (`terminal.seen`), published with
//!   the catalog (a seen `done` is `idle`).
//! - [`records`]: the small record stores in the state store (mutes, seen).
//! - [`account_usage`]: the agents' subscription quota read by tokscale
//!   (`account_usage.*`): settings copy, schedule, readings.
//! - [`tokscale`]: downloading, installing and running tokscale; its output.
//! - [`proxy`]: the machine's system proxy for the source's own requests
//!   and the CLIs it launches.
//! - [`view`]: terminal views at the backend boundary and their bounded channel.
//! - [`metered`]: the backend's calls counted for Network Debug (local, not network).
//! - [`trace`]: latency traces: open traces per client connection, timing, marks, steps.
//! - [`composite`]: several backends (e.g. Herdr and herdr-core) behind one.
//! - [`fake`]: an in-memory backend for tests (`--backend fake`).
//! - [`idmap`]: native ↔ derived ID translation of snapshots, commands and results.
//! - [`engine`]: the per-machine catalog engine (revision, diff, patches, watches).
//! - [`journal`]: the persistent command journal (§8.1).
//! - [`server`]: one framed JSON-RPC connection.
//! - [`terminal_view`]: the `terminal.view.*` views of a connection.
//! - [`daemon`]: process wiring: locks, socket, signals.
//! - [`config`]: default paths.
//! - [`worktrees`]: worktree groups and checkout status shared by the backends.

pub mod account_usage;
pub mod agent;
pub mod attachment;
pub mod backend;
pub mod composite;
pub mod config;
pub mod daemon;
pub mod engine;
pub mod fake;
pub mod files;
pub mod forward;
pub mod git;
pub mod groups;
pub mod idmap;
pub mod ids;
pub mod journal;
pub mod launch;
pub mod metered;
pub mod mutes;
pub mod proxy;
pub mod real_git;
pub mod records;
pub mod remotes;
pub mod hues;
pub mod seen;
pub mod shown;
pub mod server;
mod resources;
pub mod store;
pub mod surface;
pub mod terminal_view;
pub mod time;
pub mod tokscale;
pub mod trace;
pub mod view;
pub mod worktrees;
