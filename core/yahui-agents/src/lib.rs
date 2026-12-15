//! Native agent readers and the process-to-session binding (source side).
//!
//! - [`content`]: bodies by reference (record locators, rendering, tiers).
//! - [`image`]: an image's pixel size from its header.
//! - [`projection`]: the brand-free conversation projection readers build.
//! - [`tail`]: following a growing file (append, truncate, rewrite).
//! - [`follower`]: one conversation = tail + format + projection; patches,
//!   resets, content reads, record outcome statistics.
//! - [`tools`]: shared tool display helpers (diffs, patches, MCP, plans).
//! - [`claude`], [`codex`], [`pi`]: the native session-file formats;
//!   [`opencode`]: opencode's session database; [`agy`]: Antigravity CLI's
//!   plain transcript.
//! - [`binding`]: which session the agent process in a terminal started with.
//! - [`input`]: how a prompt and a stop are typed into an agent's TUI, and
//!   which prompt texts are refused.
//! - [`screen`]: what an agent's terminal screen shows (input box, menus,
//!   dialogs with their options) and the keys that answer a dialog.
//! - [`launch`]: starting an agent in a shell: the command line typed and
//!   what the screen shows until its session is bound.
//! - [`commands`]: the agents' slash commands (version-pinned tables, the
//!   user's and project's command and skill files) and model / effort choices.
//! - [`window`]: the context window of a conversation's model where the
//!   records do not give it (the agents' own model configuration).
//! - [`agents`]: the table of supported agents; the only place outside the
//!   readers that names one.
//!
//! Above this crate nothing names an agent: callers pass the agent kind the
//! backend detected and get a [`agents::AgentDef`] (or none).

pub mod agents;
pub mod agy;
pub mod binding;
pub mod claude;
pub mod codex;
pub mod commands;
pub mod content;
pub mod follower;
pub mod image;
pub mod input;
pub mod launch;
pub mod opencode;
pub mod pi;
pub mod projection;
pub mod screen;
pub mod tail;
pub mod tools;
pub mod window;

pub use follower::{read_all, Child, ContentError, Follower, Format, Outcome, Reread, Stats, Update};
pub use projection::{Changes, Facts, Projection, Rec};
