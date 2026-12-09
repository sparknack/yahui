//! Deterministic, keyed ID derivation (architecture §3.1, 02.05 "身份").
//!
//! `derive(kind, parts)` = HMAC-SHA256 keyed with the state store's secret over
//! an unambiguous encoding of `(kind, parts)`:
//!
//! ```text
//! "yahui.id.v1" || u64be(len kind) || kind || u64be(#parts) || (u64be(len p) || p)*
//! ```
//!
//! rendered as `<prefix>_<base32 of the first 128 bits>`. The prefix is a
//! readability aid only (clients never parse IDs); the kind is also hashed, so
//! kinds cannot collide even if prefixes were equal. Nothing is stored: the
//! same key and inputs give the same ID after a restart or a cache wipe, and a
//! new state store (new key) gives different IDs. `runtime_epoch` is never an
//! input.

use crate::store::base32;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use yahui_protocol::{MachineId, PaneId, RuntimeId, TabId, TerminalId, WorkspaceId};

type HmacSha256 = Hmac<Sha256>;

/// Entity kinds with derived IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IdKind {
    Runtime,
    Workspace,
    Tab,
    Pane,
    Terminal,
    /// An agent conversation (machine + agent kind + native session).
    Conversation,
    /// A chat binding (terminal + process birth + session).
    Binding,
}

impl IdKind {
    pub const ALL: [IdKind; 5] = [
        IdKind::Runtime,
        IdKind::Workspace,
        IdKind::Tab,
        IdKind::Pane,
        IdKind::Terminal,
    ];

    /// Name hashed into the ID.
    pub fn name(self) -> &'static str {
        match self {
            IdKind::Runtime => "runtime",
            IdKind::Workspace => "workspace",
            IdKind::Tab => "tab",
            IdKind::Pane => "pane",
            IdKind::Terminal => "terminal",
            IdKind::Conversation => "conversation",
            IdKind::Binding => "binding",
        }
    }

    /// Stable, human-readable prefix of the rendered ID.
    pub fn prefix(self) -> &'static str {
        match self {
            IdKind::Runtime => "rt",
            IdKind::Workspace => "ws",
            IdKind::Tab => "tab",
            IdKind::Pane => "pane",
            IdKind::Terminal => "term",
            IdKind::Conversation => "conv",
            IdKind::Binding => "bt",
        }
    }
}

/// Derives public IDs for one machine.
#[derive(Clone)]
pub struct IdDeriver {
    mac: HmacSha256,
    machine_id: MachineId,
}

impl std::fmt::Debug for IdDeriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("IdDeriver")
            .field("machine_id", &self.machine_id)
            .finish_non_exhaustive()
    }
}

fn put(mac: &mut HmacSha256, bytes: &[u8]) {
    mac.update(&(bytes.len() as u64).to_be_bytes());
    mac.update(bytes);
}

impl IdDeriver {
    pub fn new(key: &[u8; 32], machine_id: MachineId) -> Self {
        IdDeriver {
            mac: HmacSha256::new_from_slice(key).expect("HMAC accepts any key length"),
            machine_id,
        }
    }

    pub fn machine_id(&self) -> &MachineId {
        &self.machine_id
    }

    /// The generic derivation.
    pub fn derive(&self, kind: IdKind, parts: &[&str]) -> String {
        let mut mac = self.mac.clone();
        mac.update(b"yahui.id.v1");
        put(&mut mac, kind.name().as_bytes());
        mac.update(&(parts.len() as u64).to_be_bytes());
        for p in parts {
            put(&mut mac, p.as_bytes());
        }
        let out = mac.finalize().into_bytes();
        format!("{}_{}", kind.prefix(), base32(&out[..16]))
    }

    /// Runtime ID from `machine_id + backend + session name` (§3.1).
    pub fn runtime_id(&self, backend: &str, session_name: &str) -> RuntimeId {
        RuntimeId::from(self.derive(
            IdKind::Runtime,
            &[self.machine_id.as_str(), backend, session_name],
        ))
    }

    /// An entity ID below a runtime from the backend's native ID.
    pub fn entity_id(&self, kind: IdKind, runtime: &RuntimeId, native: &str) -> String {
        debug_assert!(kind != IdKind::Runtime);
        self.derive(kind, &[runtime.as_str(), native])
    }

    pub fn workspace_id(&self, runtime: &RuntimeId, native: &str) -> WorkspaceId {
        WorkspaceId::from(self.entity_id(IdKind::Workspace, runtime, native))
    }
    pub fn tab_id(&self, runtime: &RuntimeId, native: &str) -> TabId {
        TabId::from(self.entity_id(IdKind::Tab, runtime, native))
    }
    pub fn pane_id(&self, runtime: &RuntimeId, native: &str) -> PaneId {
        PaneId::from(self.entity_id(IdKind::Pane, runtime, native))
    }
    /// Terminal ID from the backend's native terminal identity (independent of panes).
    pub fn terminal_id(&self, runtime: &RuntimeId, native: &str) -> TerminalId {
        TerminalId::from(self.entity_id(IdKind::Terminal, runtime, native))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn d(key: u8) -> IdDeriver {
        IdDeriver::new(&[key; 32], MachineId::from("m_test"))
    }

    #[test]
    fn deterministic_and_keyed() {
        let a = d(1);
        let rt = a.runtime_id("herdr", "main");
        assert_eq!(rt, d(1).runtime_id("herdr", "main"));
        assert_ne!(rt, d(2).runtime_id("herdr", "main"));
        assert!(rt.as_str().starts_with("rt_"));
        assert_eq!(rt.as_str().len(), 3 + 26);
        assert_eq!(a.pane_id(&rt, "p1"), d(1).pane_id(&rt, "p1"));
        assert_ne!(a.pane_id(&rt, "p1"), d(2).pane_id(&rt, "p1"));
        // Machine identity is an input of runtime IDs.
        let other = IdDeriver::new(&[1; 32], MachineId::from("m_other"));
        assert_ne!(other.runtime_id("herdr", "main"), rt);
    }

    #[test]
    fn kinds_and_runtimes_do_not_collide() {
        let a = d(1);
        let rt1 = a.runtime_id("herdr", "main");
        let rt2 = a.runtime_id("herdr-core", "main");
        assert_ne!(rt1, rt2);
        let mut all = BTreeSet::new();
        for rt in [&rt1, &rt2] {
            for k in &IdKind::ALL[1..] {
                assert!(all.insert(a.entity_id(*k, rt, "x1")), "{k:?}");
            }
        }
        // Same digest input under different kinds still differs after the prefix.
        let w = a.entity_id(IdKind::Workspace, &rt1, "x1");
        let t = a.entity_id(IdKind::Tab, &rt1, "x1");
        assert_ne!(w.split('_').nth(1), t.split('_').nth(1));
    }

    #[test]
    fn encoding_is_unambiguous() {
        let a = d(1);
        assert_ne!(
            a.derive(IdKind::Pane, &["ab", "c"]),
            a.derive(IdKind::Pane, &["a", "bc"])
        );
        assert_ne!(
            a.derive(IdKind::Pane, &["a"]),
            a.derive(IdKind::Pane, &["a", ""])
        );
    }
}
