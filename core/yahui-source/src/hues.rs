//! Each workspace's own hue (catalog `Workspace.hue`; protocol/catalog.md).
//!
//! The source chooses a hue the first time it publishes a workspace and
//! keeps it, so the workspace's colour is the same on every device and
//! over a restart. No action changes it. The hue belongs to the machine the
//! workspace is on, like the times it was shown ([`crate::shown`]), and is
//! kept and pruned the same way.
//!
//! Choosing: a hue of [`PALETTE`], the one least used among the runtime's
//! living workspaces; of those, the one farthest round the circle from the
//! hue chosen last among them, so a new row differs from the one made just
//! before it; ties go to the first in [`PALETTE`]'s order. Given the
//! store, the choice is fixed.
//!
//! The store lives in the state store (`<state-dir>/hues.json`, see
//! [`crate::records`]), in the order the hues were chosen:
//!
//! ```jsonc
//! {"workspaces":[{"runtime_id":"rt-1","workspace_id":"ws-2","hue":5}]}
//! ```

use crate::shown::Listed;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use yahui_protocol::{RuntimeId, WorkspaceId};

/// The store's file name in the state directory.
pub const FILE_NAME: &str = "hues.json";

/// The hues a workspace may get, in degrees, evenly spread; the order ties
/// are broken in.
pub const PALETTE: [u16; 12] = [5, 35, 65, 95, 125, 155, 185, 215, 245, 275, 305, 335];

/// A workspace's hue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub runtime_id: RuntimeId,
    pub workspace_id: WorkspaceId,
    pub hue: u16,
}

/// Every kept hue of the machine (the file's content), in the order they
/// were chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hues {
    #[serde(default)]
    pub workspaces: Vec<Record>,
}

/// How far apart two hues are round the circle (0–180).
fn distance(a: u16, b: u16) -> u16 {
    let d = a.abs_diff(b) % 360;
    d.min(360 - d)
}

impl Hues {
    /// The kept hue of the workspace.
    pub fn hue(&self, runtime_id: &str, workspace_id: &str) -> Option<u16> {
        self.workspaces
            .iter()
            .find(|r| r.runtime_id.as_str() == runtime_id && r.workspace_id.as_str() == workspace_id)
            .map(|r| r.hue)
    }

    /// The hue a new workspace of `runtime_id` gets (module docs).
    /// `living`: the runtime's workspaces published now.
    pub fn choose(&self, runtime_id: &str, living: &HashSet<&str>) -> u16 {
        let mine = || self.workspaces.iter().filter(|r| r.runtime_id.as_str() == runtime_id);
        let used = |h: u16| mine().filter(|r| r.hue == h && living.contains(r.workspace_id.as_str())).count();
        let least = PALETTE.iter().map(|&h| used(h)).min().unwrap_or(0);
        let last = mine().filter(|r| living.contains(r.workspace_id.as_str())).last().map(|r| r.hue);
        let mut best: Option<(u16, u16)> = None;
        for &h in PALETTE.iter().filter(|&&h| used(h) == least) {
            let d = last.map_or(0, |l| distance(h, l));
            if best.is_none_or(|(_, bd)| d > bd) {
                best = Some((h, d));
            }
        }
        best.map_or(PALETTE[0], |(h, _)| h)
    }

    /// Gives every workspace of `workspaces` (runtime, workspace, order:
    /// what is published now) without a hue its hue, each runtime's in
    /// their order; whether any was chosen.
    pub fn assign<'a>(&mut self, workspaces: impl IntoIterator<Item = (&'a str, &'a str, i64)>) -> bool {
        let mut all: Vec<(&str, i64, &str)> = workspaces.into_iter().map(|(r, w, o)| (r, o, w)).collect();
        all.sort();
        let mut living: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (r, _, w) in &all {
            living.entry(r).or_default().insert(w);
        }
        let mut changed = false;
        for (r, _, w) in all {
            if self.hue(r, w).is_some() {
                continue;
            }
            let hue = self.choose(r, &living[r]);
            self.workspaces.push(Record { runtime_id: RuntimeId::from(r), workspace_id: WorkspaceId::from(w), hue });
            changed = true;
        }
        changed
    }

    /// Drops the hues of workspaces that are gone, by the rules of the
    /// shown times ([`crate::shown::Shown::prune`]); whether anything was
    /// dropped.
    pub fn prune(&mut self, runtimes: Option<&HashMap<&str, Listed<'_>>>) -> bool {
        let Some(rts) = runtimes else {
            return false;
        };
        let before = self.workspaces.len();
        self.workspaces.retain(|r| match rts.get(r.runtime_id.as_str()) {
            None => false,
            Some(live) => live.as_ref().is_none_or(|ws| ws.contains(r.workspace_id.as_str())),
        });
        before != self.workspaces.len()
    }
}

impl crate::records::Records for Hues {
    type Change = Record;
    const WHAT: &'static str = "workspace hues";
    /// Keeps `change` unless the workspace has a hue already (a hue never
    /// changes).
    fn apply(&mut self, change: &Record) -> bool {
        if self.hue(change.runtime_id.as_str(), change.workspace_id.as_str()).is_some() {
            return false;
        }
        self.workspaces.push(change.clone());
        true
    }
    fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }
    fn len(&self) -> usize {
        self.workspaces.len()
    }
}

/// The store ([`crate::records`]). `path: None` keeps it in memory only
/// (tests).
pub type HuesStore = crate::records::RecordStore<Hues>;

#[cfg(test)]
mod tests;
