//! Test Run: an agent's conversation, recorded as that agent's own output
//! (its session records in its on-disk format and the terminal screens it
//! draws), played back into a fake terminal at a pace the user controls.
//!
//! Nothing here renders or reads a conversation. The player only writes
//! what the agent would write: lines appended to the agent's session files
//! (or rows into opencode's database) under a test home, and the screen and
//! status of the terminal it runs in. The real reader of that agent
//! (`yahui-agents`), the source, the hub and the UI do the rest, exactly as
//! for a real agent.
//!
//! - [`model`]: the recording format (timeline points, off-path nodes,
//!   input rules, dialogs).
//! - [`player`]: playback, seeking (a new generation, then a fast replay up
//!   to the point), stepping, and the reaction to the user's input (the keys
//!   and text the adapter translated an action into).
//! - [`sink`]: writing the records under the test home.
//! - [`bundle`]: the recordings and the matrix built into the binary.

pub mod bundle;
pub mod clock;
pub mod model;
pub mod player;
pub mod sink;

pub use model::{Node, Recording, Rule};
pub use player::{branches, Branch, Fork, Input, Player, Reaction, State, Surface};
pub use sink::FsSink;
