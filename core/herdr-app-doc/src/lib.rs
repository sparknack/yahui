//! The `herdr-app` document: the layout herdr-app keeps in herdr-core
//! (`doc.get`/`doc.set {name: "herdr-app"}`), one per machine.
//!
//! Mirrors herdr-app `src/mirror.rs` (`Document`, `SharedSpace`,
//! `SharedTab`) and the node tree of `src/layout.rs` (`Node`, `Kind`,
//! `Content`, `Float`). Hand-written rather than compiled from those files:
//!
//! - mirror.rs lives in the GUI binary crate. It does compile outside it,
//!   together with model.rs and layout.rs (plain data code; the tests do
//!   exactly that), but `SharedSpace`/`SharedTab` fields are private, so the
//!   document can only be reached through herdr-app's whole `Model`.
//! - Upstream keeps unknown fields only on spaces and tabs (`rest`). A
//!   node, float, content or the document itself loses fields it does not
//!   know. The source writes this document as a peer of herdr-app and must
//!   not destroy what a newer herdr-app wrote, so every object here keeps
//!   its unknown fields in `rest`.
//!
//! `tests/upstream_compat.rs` compiles herdr-app's own layout.rs, model.rs
//! and mirror.rs and checks both directions against them.
//!
//! Known fields follow upstream's serde shape: a field upstream skips when
//! empty is optional here and written only when present. As upstream does,
//! a known optional field that is `null` reads as absent.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Name of the document in herdr-core.
pub const DOC_NAME: &str = "herdr-app";

/// Labels herdr-app puts on terminals it starts (herdr-app
/// `src/window.rs`): the space and tab they belong to, machine-local ids.
pub const SPACE_LABEL: &str = "herdr.space";
pub const TAB_LABEL: &str = "herdr.tab";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Document {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<Space>>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// herdr-app's "space"; a Yahui workspace.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Space {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<Tab>>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Absent: upstream reads an empty row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<Node>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A layout node: `type` is `block` (with `content`), `row`, `column` or
/// `stack` (with `children`; a stack also has `active`). Unknown types are
/// kept as they are.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<Node>>,
    /// Stack: the selected child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// `{"px": n}` or `{"weight": n}` within the parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Blocks floating over this node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<Vec<Float>>,
    /// Look, borders, padding and every other field.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What a block shows. Upstream is an untagged enum; the variant is the key
/// that is present: `terminal`, `mod` (+`props`), `tab` (or 0.1.0's
/// `context`, + `pane`) or `agent`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Content {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    #[serde(rename = "mod", default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Float {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What a block's content is, by upstream's untagged-enum order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind<'a> {
    Terminal(&'a str),
    Mod(&'a str),
    Tab(&'a str),
    Agent(&'a str),
    Unknown,
}

impl Content {
    pub fn kind(&self) -> ContentKind<'_> {
        if let Some(t) = &self.terminal {
            ContentKind::Terminal(t)
        } else if let Some(m) = &self.module {
            ContentKind::Mod(m)
        } else if let Some(t) = self.tab.as_ref().or(self.context.as_ref()) {
            ContentKind::Tab(t)
        } else if let Some(a) = &self.agent {
            ContentKind::Agent(a)
        } else {
            ContentKind::Unknown
        }
    }
}

impl Node {
    pub fn children(&self) -> &[Node] {
        self.children.as_deref().unwrap_or_default()
    }

    /// Visits this node and every descendant, depth first.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        for child in self.children() {
            child.walk(f);
        }
    }

    /// `(node or float id, terminal address)` of every terminal block,
    /// floating ones included.
    pub fn terminals(&self) -> Vec<(&str, &str)> {
        let mut out = Vec::new();
        self.walk(&mut |node| {
            if let Some(ContentKind::Terminal(t)) = node.content.as_ref().map(Content::kind) {
                out.push((node.id.as_deref().unwrap_or(""), t));
            }
            for float in node.floating.as_deref().unwrap_or_default() {
                if let Some(ContentKind::Terminal(t)) = float.content.as_ref().map(Content::kind) {
                    out.push((float.id.as_deref().unwrap_or(""), t));
                }
            }
        });
        out
    }
}

/// Why a document is not understood well enough to write back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invalid {
    UnknownNodeType(String),
    BlockWithoutContent(String),
    ContainerWithoutChildren(String),
}

impl Document {
    pub fn spaces(&self) -> &[Space] {
        self.spaces.as_deref().unwrap_or_default()
    }

    /// Structural check before the source writes this document back
    /// (docs/02-gateway/02.05-catalog.md, "降级": a document the source does
    /// not fully understand is read-only).
    pub fn validate(&self) -> Result<(), Invalid> {
        let mut problem = None;
        for space in self.spaces() {
            for tab in space.tabs.as_deref().unwrap_or_default() {
                let Some(root) = &tab.root else { continue };
                root.walk(&mut |node| {
                    if problem.is_some() {
                        return;
                    }
                    let id = node.id.clone().unwrap_or_default();
                    problem = match node.kind.as_str() {
                        "block" if node.content.is_none() => Some(Invalid::BlockWithoutContent(id)),
                        "row" | "column" | "stack" if node.children.is_none() => {
                            Some(Invalid::ContainerWithoutChildren(id))
                        }
                        "block" | "row" | "column" | "stack" => None,
                        other => Some(Invalid::UnknownNodeType(other.to_string())),
                    };
                });
            }
        }
        problem.map_or(Ok(()), Err)
    }
}
