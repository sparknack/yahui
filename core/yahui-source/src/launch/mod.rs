//! Starting an agent in a terminal's shell (`agent.launch`, 03.03 §2.2,
//! 02.06 "Agent 启动"): what the source needs beside the agent service.
//!
//! - [`adapter`]: the one boundary to the adapters' launch support
//!   (`yahui_agents::launch`): an agent's launch definition and the reading
//!   of a launching terminal's screen.
//! - [`probe`]: which agents the machine has installed (`Runtime.launchers`).
//! - [`track`]: one launch's state over time, from the reads of its screen.
//!
//! The launch itself (accepting it, the watcher, answers and messages, the
//! hand-over to the binder) is the agent service's (`agent_launch.rs`).

pub mod adapter;
pub mod probe;
pub mod track;
