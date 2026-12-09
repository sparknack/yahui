//! The recordings and the matrix, built into the binary by `build.rs`.

use crate::model::Recording;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

/// What `data/matrix.json` says about one message type.
#[derive(Debug, Clone, Deserialize)]
pub struct Type {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub badges: String,
    /// The matrix's Yahui column (`ok`, `part`, `no`, `na`, none).
    #[serde(default)]
    pub yahui: Option<String>,
    #[serde(default)]
    pub yahui_text: String,
    /// What Test Run shows for it: `renders`, `unsupported`, `na`,
    /// `not_done`.
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    pub group: String,
    pub name: String,
    /// An agent's types (the menu shows them); otherwise cross-agent rows
    /// (events, TUI operations).
    pub agent: bool,
    pub page: String,
    pub types: Vec<Type>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Matrix {
    pub sources: Vec<Value>,
    pub groups: Vec<Group>,
}

pub struct Bundle {
    pub matrix: Matrix,
    pub recordings: Vec<Arc<Recording>>,
}

#[derive(Deserialize)]
struct Raw {
    matrix: Matrix,
    recordings: Vec<Recording>,
}

static BUNDLE: OnceLock<Bundle> = OnceLock::new();

/// The built-in data (parsed once).
pub fn bundle() -> &'static Bundle {
    BUNDLE.get_or_init(|| {
        let raw: Raw = serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/bundle.json"))).expect("bundled Test Run data");
        Bundle { matrix: raw.matrix, recordings: raw.recordings.into_iter().map(Arc::new).collect() }
    })
}

/// A recording by id.
pub fn recording(id: &str) -> Option<Arc<Recording>> {
    bundle().recordings.iter().find(|r| r.id == id).cloned()
}

/// Where a matrix cell is shown: the recording and the timeline point to
/// seek to (the player is put after it). A cell an off-path node shows is
/// reached from the point whose rules lead to that node.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub recording: String,
    /// The point shown: the player seeks to `index + 1`.
    pub point: String,
    pub index: usize,
    /// The off-path node that shows the cell, when the point leads to it.
    pub via: Option<String>,
    /// The point's prerequisites.
    pub needs: Vec<String>,
}

/// Where `cell` is shown: the agent's recordings, the main one (id = agent)
/// first; a timeline point before an off-path branch.
pub fn place(cell: &str, agent: &str) -> Option<Place> {
    let mut recs: Vec<&Arc<Recording>> = bundle().recordings.iter().filter(|r| r.agent == agent).collect();
    recs.sort_by_key(|r| (r.id != agent, r.id.clone()));
    for rec in &recs {
        if let Some(i) = rec.first_covering(cell) {
            let n = &rec.timeline[i];
            return Some(Place { recording: rec.id.clone(), point: n.id.clone(), index: i, via: None, needs: n.needs.clone() });
        }
    }
    for rec in &recs {
        if let Some((i, via)) = reached_from(rec, cell) {
            let n = &rec.timeline[i];
            return Some(Place { recording: rec.id.clone(), point: n.id.clone(), index: i, via: Some(via), needs: n.needs.clone() });
        }
    }
    None
}

/// The first timeline point whose rules lead (through off-path nodes) to a
/// node covering `cell`.
fn reached_from(rec: &Recording, cell: &str) -> Option<(usize, String)> {
    for (i, n) in rec.timeline.iter().enumerate() {
        let mut seen = BTreeSet::new();
        let mut queue: VecDeque<&str> = n.on.iter().flat_map(|r| r.play.iter().map(String::as_str)).collect();
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            let Some(m) = rec.nodes.get(id) else { continue };
            if m.covers.iter().any(|c| c == cell) {
                return Some((i, id.to_owned()));
            }
            queue.extend(m.on.iter().flat_map(|r| r.play.iter().map(String::as_str)));
        }
    }
    None
}

/// The menu: per agent, its recordings and its message types with where
/// each is shown.
/// What the window shows of a recording's timeline: each point's id, kind,
/// whether it waits, the cells it covers and its branches (the rules that
/// play off-path nodes, [`crate::player::branches`]).
pub fn timeline(rec: &Recording) -> Value {
    rec.timeline
        .iter()
        .map(|n| json!({"id": n.id, "kind": n.kind, "wait": n.wait, "covers": n.covers, "branches": crate::player::branches(n)}))
        .collect()
}

pub fn catalog() -> Value {
    let b = bundle();
    let groups: Vec<Value> = b
        .matrix
        .groups
        .iter()
        .filter(|g| g.agent)
        .map(|g| {
            let recordings: Vec<Value> = b
                .recordings
                .iter()
                .filter(|r| r.agent == g.group)
                .map(|r| {
                    json!({
                        "id": r.id, "name": r.name, "about": r.about, "points": r.timeline.len(),
                        "timeline": timeline(r),
                    })
                })
                .collect();
            let types: Vec<Value> = g
                .types
                .iter()
                .map(|t| {
                    let p = place(&t.id, &g.group);
                    json!({
                        "id": t.id, "name": t.name, "yahui": t.yahui, "yahui_text": t.yahui_text,
                        "result": t.result, "note": t.note,
                        "recording": p.as_ref().map(|p| &p.recording),
                        "point": p.as_ref().map(|p| &p.point),
                        "index": p.as_ref().map(|p| p.index),
                        "via": p.as_ref().and_then(|p| p.via.as_ref()),
                        "needs": p.as_ref().map(|p| p.needs.clone()).unwrap_or_default(),
                    })
                })
                .collect();
            json!({"agent": g.group, "name": g.name, "page": g.page, "recordings": recordings, "types": types})
        })
        .collect();
    json!({"sources": b.matrix.sources, "agents": groups})
}
