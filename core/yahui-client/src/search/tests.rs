use super::*;
use crate::groups::StoreState;
use serde_json::{json, Value};

/// Two machines in the shape real catalogs have: `yahui` on both (a shared
/// project), on A also its linked worktree `feature-login` and `Notes Café`;
/// tabs with given names, panes with and without titles, agents with and
/// without a conversation title, a terminal in no pane; one group.
struct Fixture {
    a: CatalogState,
    b: CatalogState,
    ids: [MachineId; 2],
    stores: Vec<GroupStore>,
}

fn ws(id: &str, label: &str, order: i64, worktree: Option<(&str, bool, &str)>, branch: Option<&str>, root: &str, shown: Option<&str>) -> Value {
    let wt = worktree.map(|(key, linked, path)| {
        json!({"repo_key": key, "repo_name": "yahui-repo", "checkout_path": path, "is_linked_worktree": linked})
    });
    json!({"id": id, "runtime_id": "rt", "label": label, "order": order, "active_tab_id": null, "worktree": wt,
           "branch": branch, "root": root, "shown_at": shown, "revision": "1"})
}

fn tab(id: &str, ws: &str, label: &str, order: i64, panes: &[&str]) -> Value {
    let layout = panes.iter().rev().fold(Value::Null, |rest, p| {
        let leaf = json!({"kind": "pane", "pane_id": p});
        if rest.is_null() { leaf } else { json!({"kind": "split", "axis": "horizontal", "ratio": 0.5, "first": leaf, "second": rest}) }
    });
    json!({"id": id, "workspace_id": ws, "label": label, "order": order, "pane_ids": panes, "layout": layout, "revision": "1"})
}

fn pane(id: &str, ws: &str, tab: &str, title: Option<&str>, term: &str) -> Value {
    json!({"id": id, "runtime_id": "rt", "workspace_id": ws, "tab_id": tab, "title": title,
           "content": {"kind": "terminal", "terminal_id": term}, "revision": "1"})
}

/// (id, title, agent (kind, name), status (state, observed at), conversation title).
fn term(id: &str, title: Option<&str>, agent: Option<(&str, Option<&str>)>, status: Option<(&str, &str)>, conv: Option<&str>) -> Value {
    json!({"id": id, "runtime_id": "rt", "lifecycle": "live", "parent_terminal_id": null, "cwd": null, "title": title,
           "status": status.map(|(s, at)| json!({"state": s, "reason": null, "source": "backend_detected", "observed_at": at})),
           "agent": agent.map(|(k, n)| json!({"kind": k, "name": n, "identified_by": "backend"})),
           "active_conversation_id": null, "conversation_title": conv,
           "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
           "write_gate": "free", "transcript_state": "unsupported", "capabilities": [], "revision": "1"})
}

fn catalog(m: &str, ws: Vec<Value>, tabs: Vec<Value>, panes: Vec<Value>, terms: Vec<Value>) -> CatalogState {
    let snap = json!({"machine_id": m, "revision": "1", "home": "/Users/example",
        "runtimes": [{"id": "rt", "machine_id": m, "backend": "herdr", "session_name": "default", "epoch": "e",
            "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": []}],
        "workspaces": ws, "tabs": tabs, "panes": panes, "terminals": terms});
    CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap()
}

fn fixture() -> Fixture {
    let a = catalog(
        "A",
        vec![
            ws("a-yahui", "yahui", 0, Some(("k", false, "/Users/example/src/yahui")), Some("main"), "/Users/example/src/yahui", Some("2026-01-01T00:01:00Z")),
            ws("a-login", "feature-login", 1, Some(("k", true, "/Users/example/src/wt/login-work")), Some("feature/login"), "/Users/example/src/wt/login-work", Some("2026-01-01T00:05:00Z")),
            ws("a-notes", "Notes Café", 2, None, None, "/Users/example/notes", None),
            ws("a-home", "home", 3, None, None, "/Users/example", None),
        ],
        vec![
            tab("a-yahui-1", "a-yahui", "server", 0, &["p1", "p2"]),
            tab("a-yahui-2", "a-yahui", "logs", 1, &["p3", "p6"]),
            tab("a-login-1", "a-login", "1", 0, &["p4"]),
            tab("a-notes-1", "a-notes", "日本語メモ", 0, &["p5"]),
        ],
        vec![
            pane("p1", "a-yahui", "a-yahui-1", None, "t1"),
            pane("p2", "a-yahui", "a-yahui-1", Some("tail"), "t2"),
            pane("p3", "a-yahui", "a-yahui-2", None, "t3"),
            // The parser agent shown in a second pane too.
            pane("p6", "a-yahui", "a-yahui-2", None, "t1"),
            pane("p4", "a-login", "a-login-1", None, "t4"),
            pane("p5", "a-notes", "a-notes-1", None, "t5"),
        ],
        vec![
            term("t1", Some("codex"), Some(("codex", None)), Some(("working", "2026-01-01T00:02:00Z")), Some("Fix the parser")),
            term("t2", Some("less server.log"), None, None, None),
            term("t3", None, None, None, None),
            term("t4", Some("Refactor tokens"), Some(("claude", None)), Some(("idle", "2026-01-01T00:03:00Z")), None),
            term("t5", Some("vim"), None, None, None),
            term("t9", Some("watcher"), None, None, None),
        ],
    );
    let b = catalog(
        "B",
        vec![ws("b-yahui", "yahui", 0, Some(("k", false, "/Users/example/yahui")), Some("main"), "/Users/example/yahui", None)],
        vec![tab("b-yahui-1", "b-yahui", "build", 0, &["q1"])],
        vec![pane("q1", "b-yahui", "b-yahui-1", None, "u1")],
        vec![term("u1", None, Some(("codex", None)), Some(("done", "2026-01-01T00:04:00Z")), Some("Build the docs"))],
    );
    let stores = vec![GroupStore {
        machine_id: "A".into(),
        cache_epoch: "c1".into(),
        revision: yahui_protocol::Revision::from(1u64),
        groups: vec![yahui_protocol::groups::WorkspaceGroup { id: "g1".into(), name: "Release".into(), members: Vec::new() }],
        state: StoreState::Live,
    }];
    Fixture { a, b, ids: [MachineId::from("A"), MachineId::from("B")], stores }
}

impl Fixture {
    fn sources(&self) -> Vec<SidebarSource<'_>> {
        let src = |id, name, names, c| SidebarSource {
            id,
            name,
            names,
            reachable: true,
            upgrade_required: false,
            catalog: Some(c),
            catalog_stale: false,
            speaks_groups: true,
            held: false,
            group_writes: true,
            first_hub_local: false,
            titles: None,
        };
        vec![
            src(&self.ids[0], "machine-a", [Some("Studio Mac"), Some("machine-a")], &self.a),
            src(&self.ids[1], "machine-b", [None, None], &self.b),
        ]
    }

    fn find(&self, q: &str) -> Vec<SearchHit> {
        search(q, &self.sources(), &self.stores, &SidebarPrefs::default(), &[], None)
    }
}

/// A hit as its path's texts joined by " > ".
fn path(h: &SearchHit) -> String {
    h.segments.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" > ")
}

fn paths(hits: &[SearchHit]) -> Vec<String> {
    hits.iter().map(path).collect()
}

/// The emphasised parts of every segment (and of its extra) of `h`.
fn emphasis(h: &SearchHit) -> Vec<String> {
    fn part(t: &str, r: &[TextRange]) -> Vec<String> {
        let u: Vec<u16> = t.encode_utf16().collect();
        r.iter().map(|r| String::from_utf16(&u[r.start as usize..(r.start + r.len) as usize]).unwrap()).collect()
    }
    h.segments
        .iter()
        .flat_map(|s| {
            let mut v = part(&s.text, &s.matched);
            if let Some(e) = &s.extra {
                v.extend(part(&e.text, &e.matched).into_iter().map(|p| format!("+{p}")));
            }
            v
        })
        .collect()
}

#[test]
fn every_kind_of_item_is_found_by_its_own_name() {
    let f = fixture();
    let kinds = |q: &str| f.find(q).iter().map(|h| (h.kind, path(h))).collect::<Vec<_>>();
    assert!(kinds("yahui").contains(&(HitKind::Project, "yahui".into())));
    assert!(kinds("machine-b").contains(&(HitKind::Machine, "machine-b".into())));
    assert_eq!(kinds("release"), vec![(HitKind::Group, "Release".into())]);
    assert_eq!(kinds("feature-login"), vec![(HitKind::Workspace, "machine-a > feature-login".into())]);
    assert_eq!(kinds("logs"), vec![(HitKind::Tab, "machine-a > yahui > logs".into())]);
    assert_eq!(kinds("tail"), vec![(HitKind::Pane, "machine-a > yahui > server > tail".into())]);
    assert_eq!(kinds("watcher"), vec![(HitKind::Terminal, "machine-a > watcher".into())]);
    assert_eq!(kinds("parser"), vec![(HitKind::Agent, "machine-a > yahui > server > Fix the parser".into())]);
}

#[test]
fn hidden_fields_are_matched_and_shown_as_the_segments_extra() {
    let f = fixture();
    // A branch, a folder, an agent's kind, a machine's other name, a pane's terminal's title.
    let one = |q: &str| {
        let h = f.find(q);
        assert_eq!(h.len(), 1, "{q}: {:?}", paths(&h));
        (path(&h[0]), emphasis(&h[0]))
    };
    assert_eq!(one("feature/login"), ("machine-a > feature-login".into(), vec!["+feature/login".into()]));
    assert_eq!(one("login-work"), ("machine-a > feature-login".into(), vec!["+login-work".into()]));
    assert_eq!(one("claude"), ("machine-a > feature-login > 1 > Refactor tokens".into(), vec!["+claude".into()]));
    assert_eq!(one("studio"), ("machine-a".into(), vec!["+Studio".into()]));
    assert_eq!(one("server.log"), ("machine-a > yahui > server > tail".into(), vec!["+server.log".into()]));
}

#[test]
fn a_folder_is_the_checkouts_last_components_never_the_home_path() {
    let f = fixture();
    // `example` is the home's name: no workspace has it as its folder.
    assert!(f.find("example").is_empty(), "{:?}", paths(&f.find("example")));
    assert!(f.find("Users").is_empty());
    assert_eq!(paths(&f.find("src/yahui")), vec!["machine-a > yahui"]);
}

#[test]
fn an_agent_and_its_pane_are_one_hit() {
    let f = fixture();
    let h = f.find("Fix the parser");
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].kind, HitKind::Agent);
    assert_eq!(h[0].mark, Some(HitMark { kind: Some("codex".into()), state: Some("working".into()) }));
    let t = &h[0].target;
    assert_eq!(
        (t.machine_id.as_ref().map(|m| m.as_str()), t.workspace_id.as_ref().map(|x| x.as_str()), t.tab_id.as_ref().map(|x| x.as_str()),
         t.pane_id.as_ref().map(|x| x.as_str()), t.terminal_id.as_ref().map(|x| x.as_str()), t.row_id.as_deref()),
        (Some("A"), Some("a-yahui"), Some("a-yahui-1"), Some("p1"), Some("t1"), Some("agent:t1"))
    );
    assert_eq!(h[0].rows, vec!["agent:t1", "workspace:a-yahui"]);
    // Its pane is no hit of its own: the agent's name finds only agents.
    assert!(f.find("codex").iter().all(|h| h.kind == HitKind::Agent));
}

#[test]
fn an_agent_is_titled_as_its_agents_row() {
    let f = fixture();
    let titles: Vec<String> = f.find("parser").iter().map(|h| h.segments.last().unwrap().text.clone()).collect();
    // The conversation's title (the catalog's); without one, the title the agent set on its terminal.
    assert_eq!(titles, vec!["Fix the parser"]);
    assert_eq!(f.find("refactor")[0].segments.last().unwrap().text, "Refactor tokens");
}

#[test]
fn every_word_must_be_found_and_one_in_the_items_own_segment() {
    let f = fixture();
    // A machine's name alone finds the machine, none of its panes.
    let alone = f.find("machine-a");
    assert_eq!(paths(&alone), vec!["machine-a"]);
    // A machine word and an agent word: that agent on that machine.
    let both = f.find("machine-b codex");
    assert_eq!(paths(&both), vec!["machine-b > yahui > build > Build the docs"]);
    assert_eq!(emphasis(&both[0]), vec!["machine-b", "+codex"]);
    assert!(f.find("machine-b parser").is_empty(), "every word is needed");
}

#[test]
fn case_diacritics_and_any_script_are_matched() {
    let f = fixture();
    assert_eq!(paths(&f.find("CAFE")), vec!["machine-a > Notes Café"]);
    assert_eq!(emphasis(&f.find("cafe")[0]), vec!["Café"]);
    // A decomposed accent in the query.
    assert_eq!(paths(&f.find("cafe\u{301}")), vec!["machine-a > Notes Café"]);
    assert_eq!(paths(&f.find("メモ")), vec!["machine-a > Notes Café > 日本語メモ"]);
    assert_eq!(emphasis(&f.find("メモ")[0]), vec!["メモ"]);
}

#[test]
fn matched_ranges_are_utf16_and_cover_every_word_in_every_segment() {
    let f = fixture();
    let h = &f.find("notes 日本")[0];
    assert_eq!(h.segments[1].matched, vec![TextRange { start: 0, len: 5 }]);
    assert_eq!(h.segments[2].matched, vec![TextRange { start: 0, len: 2 }]);
    let accent = &f.find("café")[0];
    assert_eq!(accent.segments.last().unwrap().matched, vec![TextRange { start: 6, len: 4 }]);
    // A decomposed accent after the match is inside its range; a folded ß is two chars of one.
    let t = fold("Cafe\u{301} Straße");
    assert_eq!(t.range(t.find(&fold_word("cafe")).next().unwrap(), 4), TextRange { start: 0, len: 5 });
    assert_eq!(t.range(t.find(&fold_word("strass")).next().unwrap(), 6), TextRange { start: 6, len: 5 });
}

#[test]
fn hits_rank_by_where_the_words_were_found() {
    let f = fixture();
    // Start of the own text, a word's start in it, elsewhere in it, a hidden field.
    let hits = f.find("log");
    assert_eq!(
        paths(&hits),
        vec!["machine-a > yahui > logs", "machine-a > feature-login", "machine-a > yahui > server > tail"],
    );
}

#[test]
fn ties_go_to_what_was_used_last_then_the_trees_order() {
    let f = fixture();
    // Both yahui workspaces start with the word: A's was shown, B's never.
    let yahui = |h: &&SearchHit| h.kind == HitKind::Workspace && path(h).ends_with("> yahui");
    let ws: Vec<String> = f.find("yahui").iter().filter(yahui).map(path).collect();
    assert_eq!(ws, vec!["machine-a > yahui", "machine-b > yahui"]);
    // A visit of this device makes B's the last used.
    let own = [Shown { machine_id: "B".into(), workspace_id: "b-yahui".into(), at_ms: i64::MAX / 2 }];
    let hits = search("yahui", &f.sources(), &f.stores, &SidebarPrefs::default(), &own, None);
    let ws: Vec<String> = hits.iter().filter(yahui).map(path).collect();
    assert_eq!(ws, vec!["machine-b > yahui", "machine-a > yahui"]);
    // Agents (both found by their kind) by their latest activity.
    let agents: Vec<String> = f.find("codex").iter().map(path).collect();
    assert_eq!(agents, vec!["machine-b > yahui > build > Build the docs", "machine-a > yahui > server > Fix the parser"]);
}

#[test]
fn the_count_is_capped() {
    let f = fixture();
    let all = f.find("a");
    assert!(all.len() > 3);
    let capped = search("a", &f.sources(), &f.stores, &SidebarPrefs::default(), &[], Some(3));
    assert_eq!(paths(&capped), paths(&all)[..3].to_vec());
}

#[test]
fn targets_and_rows_lead_to_the_item() {
    let f = fixture();
    let tab = &f.find("logs")[0];
    assert_eq!(tab.target.tab_id.as_ref().map(|t| t.as_str()), Some("a-yahui-2"));
    assert_eq!((tab.target.row_id.as_deref(), tab.rows.clone()), (None, vec!["workspace:a-yahui".to_owned()]));
    let project = f.find("yahui").into_iter().find(|h| h.kind == HitKind::Project).unwrap();
    assert_eq!((project.target.row_id.as_deref(), project.target.machine_id.clone()), (Some("project:yahui"), None));
    let group = &f.find("release")[0];
    assert_eq!(group.target.row_id.as_deref(), Some("group:A/g1"));
    let loose = &f.find("watcher")[0];
    assert_eq!((loose.target.terminal_id.as_ref().map(|t| t.as_str()), loose.target.pane_id.clone()), (Some("t9"), None));
    assert!(loose.rows.is_empty());
}

#[test]
fn an_empty_query_finds_nothing() {
    let f = fixture();
    assert!(f.find("  ").is_empty());
}

impl Fixture {
    fn places(&self, list: PlaceList, prefs: &SidebarPrefs, current: Option<(&str, &str)>) -> Places {
        let now = crate::usage::unix_ms("2026-01-01T01:00:00Z").unwrap();
        let current = current.map(|(m, w)| (MachineId::from(m), WorkspaceId::from(w)));
        places(list, &self.sources(), &self.stores, prefs, &[], now, current.as_ref().map(|(m, w)| (m, w)))
    }
}

/// A list's lines as their paths, set in by two spaces a level.
fn lines(p: &Places) -> Vec<String> {
    p.lines.iter().map(|l| format!("{}{}", "  ".repeat(l.depth as usize), path(&l.hit))).collect()
}

#[test]
fn recent_lists_the_recent_places_latest_first_without_the_current_one() {
    let f = fixture();
    let all = f.places(PlaceList::Recent, &SidebarPrefs::default(), None);
    assert_eq!(lines(&all), vec!["machine-a > feature-login", "machine-a > yahui"]);
    assert!(all.lines.iter().all(|l| l.hit.kind == HitKind::Workspace
        && l.hit.segments.iter().all(|s| s.matched.is_empty() && s.extra.is_none())));
    // On the latest place, the first line is the one before it.
    let on = f.places(PlaceList::Recent, &SidebarPrefs::default(), Some(("A", "a-login")));
    assert_eq!((lines(&on), on.current), (vec!["machine-a > yahui".to_owned()], None));
}

#[test]
fn nearby_lists_every_workspace_in_the_sidebars_order_each_once() {
    let f = fixture();
    // Shared projects first (a project's worktrees side by side, as the sidebar lists them there), then
    // the machines, each with its Home first; each workspace once.
    let shared = f.places(PlaceList::Nearby, &SidebarPrefs::default(), Some(("A", "a-notes")));
    assert_eq!(
        lines(&shared),
        vec!["machine-a > yahui", "machine-a > feature-login", "machine-b > yahui", "machine-a > home", "machine-a > Notes Café"]
    );
    assert_eq!(shared.current, Some(4));
}

#[test]
fn nearby_sets_a_linked_worktree_in_under_its_workspace() {
    let f = fixture();
    let prefs = SidebarPrefs { group_projects: false, ..SidebarPrefs::default() };
    let p = f.places(PlaceList::Nearby, &prefs, Some(("B", "b-yahui")));
    assert_eq!(
        lines(&p),
        vec!["machine-a > home", "machine-a > yahui", "  machine-a > feature-login", "machine-a > Notes Café", "machine-b > yahui"]
    );
    assert_eq!(p.current, Some(4));
    // No current place shown: no current line.
    assert_eq!(f.places(PlaceList::Nearby, &prefs, None).current, None);
}

/// The home workspace is its Home row (sidebar rule 10): its hit leads to that row, the other
/// workspaces in the home folder are set in under it and take no project name from it.
#[test]
fn the_home_workspace_leads_to_its_home_row() {
    let a = catalog(
        "A",
        vec![
            ws("h", "~", 0, None, None, "/Users/example", None),
            ws("n", "scratch", 1, None, None, "/Users/example", None),
        ],
        vec![tab("h-1", "h", "1", 0, &["p1"])],
        vec![pane("p1", "h", "h-1", None, "t1")],
        vec![term("t1", Some("zsh"), None, None, None)],
    );
    let id = MachineId::from("A");
    let src = SidebarSource {
        id: &id,
        name: "machine-a",
        names: [None, None],
        reachable: true,
        upgrade_required: false,
        catalog: Some(&a),
        catalog_stale: false,
        speaks_groups: true,
        held: false,
        group_writes: true,
        first_hub_local: false,
        titles: None,
    };
    let find = |q: &str| search(q, &[src], &[], &SidebarPrefs::default(), &[], None);
    let home = find("~").into_iter().find(|h| h.kind == HitKind::Workspace).unwrap();
    assert_eq!(home.target.workspace_id.as_ref().map(|w| w.as_str()), Some("h"));
    assert_eq!((home.target.row_id.as_deref(), home.rows.clone()), (Some("machine:A/home/rt"), vec!["machine:A/home/rt".to_owned()]));
    let pane = find("zsh").into_iter().find(|h| h.kind == HitKind::Pane).unwrap();
    assert_eq!(pane.rows, vec!["machine:A/home/rt".to_owned()]);
    assert!(paths(&find("home")).is_empty(), "the Home row's title is no project of the others");
    let now = crate::usage::unix_ms("2026-01-01T01:00:00Z").unwrap();
    let p = places(PlaceList::Nearby, &[src], &[], &SidebarPrefs::default(), &[], now, Some((&id, &WorkspaceId::from("n"))));
    assert_eq!(lines(&p), vec!["machine-a > ~", "  machine-a > scratch"]);
    assert_eq!(p.current, Some(1));
}
