//! Shim for herdr's `crate::agent_resume` (src/agent_resume.rs), whose real
//! file depends on agent detection. The API schema names only this enum
//! (`AgentSessionRef::kind`). Checked against upstream by
//! `tests/shim_drift.rs`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionRefKind {
    Id,
    Path,
}
