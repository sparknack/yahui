//! The search (`yahui_client::search`) as plain records: ranked hits, each
//! drawn as its path of segments. The apps draw them and parse nothing.

use yahui_client::search as s;

/// What a hit, or one segment of its path, is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SearchKind {
    Project,
    Machine,
    Group,
    Workspace,
    Tab,
    Pane,
    /// A terminal in no pane.
    Terminal,
    Agent,
}

impl From<s::HitKind> for SearchKind {
    fn from(k: s::HitKind) -> Self {
        match k {
            s::HitKind::Project => SearchKind::Project,
            s::HitKind::Machine => SearchKind::Machine,
            s::HitKind::Group => SearchKind::Group,
            s::HitKind::Workspace => SearchKind::Workspace,
            s::HitKind::Tab => SearchKind::Tab,
            s::HitKind::Pane => SearchKind::Pane,
            s::HitKind::Terminal => SearchKind::Terminal,
            s::HitKind::Agent => SearchKind::Agent,
        }
    }
}

/// A part of a text in UTF-16 code units (an `NSRange`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SearchRange {
    pub start: u32,
    pub len: u32,
}

fn ranges(r: Vec<s::TextRange>) -> Vec<SearchRange> {
    r.into_iter().map(|r| SearchRange { start: r.start, len: r.len }).collect()
}

/// A hidden field a word was found in (a branch, a folder, an agent's kind):
/// display, dim after the segment's text, `matched` emphasised.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchExtra {
    pub text: String,
    pub matched: Vec<SearchRange>,
}

/// One level of a hit's path. Display: `text` with `matched` emphasised,
/// then `extra`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchSegment {
    pub role: SearchKind,
    pub text: String,
    pub matched: Vec<SearchRange>,
    pub extra: Option<SearchExtra>,
}

/// An agent's mark: its brand key and its state word (none: muted or none).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchMark {
    pub kind: Option<String>,
    pub state: Option<String>,
}

/// Where a hit leads. Control: the app's jump.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct SearchTarget {
    pub machine_id: Option<String>,
    pub workspace_id: Option<String>,
    pub tab_id: Option<String>,
    pub pane_id: Option<String>,
    pub terminal_id: Option<String>,
    /// The sidebar row of the item itself (a project, machine, workspace or
    /// agent row; a group's filter id); none for a tab, a pane, a terminal
    /// in no pane.
    pub row_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchHit {
    pub kind: SearchKind,
    /// Outermost first; the last is the item's own.
    pub segments: Vec<SearchSegment>,
    pub mark: Option<SearchMark>,
    pub target: SearchTarget,
    /// Control: the rows a narrowed sidebar keeps for it (its own row, the
    /// workspace row it is in).
    pub rows: Vec<String>,
}

impl From<s::SearchHit> for SearchHit {
    fn from(h: s::SearchHit) -> Self {
        SearchHit {
            kind: h.kind.into(),
            segments: h
                .segments
                .into_iter()
                .map(|g| SearchSegment {
                    role: g.role.into(),
                    text: g.text,
                    matched: ranges(g.matched),
                    extra: g.extra.map(|e| SearchExtra { text: e.text, matched: ranges(e.matched) }),
                })
                .collect(),
            mark: h.mark.map(|m| SearchMark { kind: m.kind, state: m.state }),
            target: SearchTarget {
                machine_id: h.target.machine_id.map(|x| x.0),
                workspace_id: h.target.workspace_id.map(|x| x.0),
                tab_id: h.target.tab_id.map(|x| x.0),
                pane_id: h.target.pane_id.map(|x| x.0),
                terminal_id: h.target.terminal_id.map(|x| x.0),
                row_id: h.target.row_id,
            },
            rows: h.rows,
        }
    }
}

/// The empty field's two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PlaceList {
    Recent,
    Nearby,
}

impl From<PlaceList> for s::PlaceList {
    fn from(l: PlaceList) -> Self {
        match l {
            PlaceList::Recent => s::PlaceList::Recent,
            PlaceList::Nearby => s::PlaceList::Nearby,
        }
    }
}

/// A workspace: the one the window shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlaceRef {
    pub machine_id: String,
    pub workspace_id: String,
}

/// A line of a list. Display: the hit as a path, set in by `depth` levels.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlaceLine {
    pub hit: SearchHit,
    pub depth: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Places {
    pub lines: Vec<PlaceLine>,
    /// Control: the line of the place the window shows (Nearby's starting
    /// highlight).
    pub current: Option<u32>,
}

impl From<s::Places> for Places {
    fn from(p: s::Places) -> Self {
        Places {
            lines: p.lines.into_iter().map(|l| PlaceLine { hit: l.hit.into(), depth: l.depth }).collect(),
            current: p.current,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every part of a hit crosses the boundary as the search made it.
    #[test]
    fn a_hit_crosses_the_boundary() {
        let h = s::SearchHit {
            kind: s::HitKind::Agent,
            segments: vec![s::HitSegment {
                role: s::HitKind::Agent,
                text: "Fix it".into(),
                matched: vec![s::TextRange { start: 0, len: 3 }],
                extra: Some(s::SegmentExtra { text: "codex".into(), matched: vec![s::TextRange { start: 1, len: 2 }] }),
            }],
            mark: Some(s::HitMark { kind: Some("codex".into()), state: None }),
            target: s::HitTarget { terminal_id: Some("t1".into()), row_id: Some("agent:t1".into()), ..s::HitTarget::default() },
            rows: vec!["agent:t1".into()],
        };
        let f = SearchHit::from(h);
        assert_eq!(f.kind, SearchKind::Agent);
        assert_eq!(f.segments[0].matched, vec![SearchRange { start: 0, len: 3 }]);
        assert_eq!(f.segments[0].extra.as_ref().map(|e| e.text.as_str()), Some("codex"));
        assert_eq!(f.mark, Some(SearchMark { kind: Some("codex".into()), state: None }));
        assert_eq!((f.target.terminal_id.as_deref(), f.target.row_id.as_deref()), (Some("t1"), Some("agent:t1")));
        assert_eq!(f.rows, vec!["agent:t1"]);
    }

    /// A list crosses with its lines' depths and its current index.
    #[test]
    fn places_cross_the_boundary() {
        let hit = s::SearchHit {
            kind: s::HitKind::Workspace,
            segments: Vec::new(),
            mark: None,
            target: s::HitTarget::default(),
            rows: Vec::new(),
        };
        let p = Places::from(s::Places {
            lines: vec![s::PlaceLine { hit: hit.clone(), depth: 0 }, s::PlaceLine { hit, depth: 1 }],
            current: Some(1),
        });
        assert_eq!((p.lines.iter().map(|l| l.depth).collect::<Vec<_>>(), p.current), (vec![0, 1], Some(1)));
        assert_eq!(p.lines[1].hit.kind, SearchKind::Workspace);
    }
}
