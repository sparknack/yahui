//! The agent session protocol: the unified representation of what a coding
//! agent in a terminal shows (docs/03-agents/03.03-message-representation.md).
//!
//! - [`content`]: bodies (inline up to 32 KiB, else by reference), content
//!   blocks and chunked content reads.
//! - [`item`]: the timeline item and its kinds; [`tool`]: tool calls and their
//!   typed display data; [`turn`]: turns and their outcomes.
//! - [`request`]: requests to the user (permission, question, plan approval,
//!   form, link, ...) and their options.
//! - [`live`]: what the agent is doing now (activity, pending requests, queue,
//!   plan, tasks, goal, schedules, limit, retry).
//! - [`session`]: conversation header, session information, capabilities and
//!   the chat binding.
//! - [`transport`]: watch, history, patches, resets, content reads.
//! - [`intent`]: the client intents (prompt, stop, answer, setting) and their results.
//! - [`launch`]: an agent Yahui starts in a terminal's shell, while it starts
//!   (`Terminal.launch`), and the words of its commands.
//! - [`commands`]: the composer's slash commands and model / effort choices.
//! - [`state`]: the client-side reducer and the outbox of Yahui's own sends.
//!
//! Unknown-handling rule: Yahui's own vocabularies (item kinds, block types,
//! display types) are closed, because source, hub and client are one build.
//! Every word that comes from an agent (tool kind and state, option kind,
//! plan status, outcome words, setting categories, ...) is an open vocabulary
//! whose unknown words are kept verbatim; an agent record the source cannot
//! map becomes an `unsupported` item; an unknown tool is an ordinary tool call
//! without typed display data.

pub mod commands;
pub mod content;
pub mod intent;
pub mod item;
pub mod launch;
pub mod live;
pub mod request;
pub mod session;
pub mod state;
pub mod tool;
pub mod transport;
pub mod turn;

use crate::macros::id_type;

id_type! {
    /// A timeline item, stable across history reads and live updates.
    ItemId,
    /// A turn of a conversation.
    TurnId,
    /// A request to the user; stable while the same dialog is shown.
    RequestId,
    /// One option of a request or of a question.
    OptionId,
    /// One question inside a question or form request.
    QuestionId,
    /// A sub-agent, background task or monitor.
    TaskId,
    /// An immutable body that is fetched in chunks.
    ContentId,
    /// Opaque history paging cursor; clients never build one.
    HistoryCursor,
    /// Version reference of a chat binding (terminal process + session).
    BindingToken,
    /// An uploaded attachment bound to a target and device.
    AttachmentId,
    /// One start of an agent in a terminal (`Terminal.launch.id`).
    LaunchId,
}

/// RFC 3339 timestamp as given by the source.
pub type Timestamp = String;

pub use commands::*;
pub use content::*;
pub use intent::*;
pub use item::*;
pub use launch::*;
pub use live::*;
pub use request::*;
pub use session::*;
pub use state::{held_text_matches, is_command_text, normalised_prompt, AgentStateError, ConversationState, Outbox, OutboxEntry};
pub use tool::*;
pub use transport::*;
pub use turn::*;
