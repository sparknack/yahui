//! `pane.move` against a scripted Herdr: for each drop, the Herdr session
//! before it, the protocol action, and the Herdr commands sent in order with
//! Herdr's answers; for every step that can fail, what follows and what the
//! command returns. Answers are in Herdr v0.9.5's wire form, as a Herdr
//! server answered each sequence (fields the backend does not read are left
//! empty): pane IDs kept inside a workspace and new in another, the tab
//! left empty closed (`closed_tab_id`, and `closed_workspace_id` for a
//! workspace left empty), a closed target answered `target_pane_not_found`
//! with the pane still in the new tab, a zoomed tab `zoomed_tab` both ways,
//! swap refusals as `changed: false` with `not_found` or `cross_tab`.

use std::cell::RefCell;
use std::collections::VecDeque;

use herdr_client::wire::api::schema::{
    LayoutNode, PaneMoveDestination, PaneMoveResult, PaneSwapResult, SessionSnapshot,
};
use serde_json::{json, Value};
use yahui_protocol::command::{ManagementResult as R, PaneMove, PaneMoved};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

use super::{run, PaneCalls};

/// What the scripted Herdr does with the next call.
enum Answer {
    /// The `result` of a success response.
    Ok(Value),
    /// An error response.
    Err(&'static str),
    /// Sent, and the connection closed without an answer.
    Unanswered,
    /// The socket refused the connection: nothing was sent.
    Offline,
}

/// Records every call as `[method, args…]` and answers from the script.
struct Herdr {
    script: RefCell<VecDeque<Answer>>,
    sent: RefCell<Vec<Value>>,
}

impl Herdr {
    fn answer(&self, call: Value) -> Result<Value, herdr_client::ApiError> {
        let n = self.sent.borrow().len();
        self.sent.borrow_mut().push(call.clone());
        match self.script.borrow_mut().pop_front() {
            Some(Answer::Ok(v)) => Ok(v),
            Some(Answer::Err(code)) => Err(herdr_client::ApiError::Herdr {
                code: code.to_owned(),
                message: format!("scripted {code}"),
            }),
            Some(Answer::Unanswered) => Err(herdr_client::ApiError::NoResponse),
            Some(Answer::Offline) => Err(herdr_client::ApiError::Io(std::io::Error::from(
                std::io::ErrorKind::ConnectionRefused,
            ))),
            None => panic!("call {n} not in the script: {call}"),
        }
    }
}

impl PaneCalls for Herdr {
    async fn pane_move(
        &self,
        pane_id: &str,
        to: PaneMoveDestination,
    ) -> Result<PaneMoveResult, herdr_client::ApiError> {
        let v = self.answer(json!(["pane.move", pane_id, to]))?;
        Ok(serde_json::from_value(v).expect("a pane.move result"))
    }
    async fn pane_swap(
        &self,
        pane_id: &str,
        with: &str,
    ) -> Result<PaneSwapResult, herdr_client::ApiError> {
        let v = self.answer(json!(["pane.swap", pane_id, with]))?;
        Ok(serde_json::from_value(v).expect("a pane.swap result"))
    }
    async fn layout(&self, tab_id: &str) -> Result<LayoutNode, herdr_client::ApiError> {
        let v = self.answer(json!(["layout.export", tab_id]))?;
        Ok(serde_json::from_value(v).expect("a layout tree"))
    }
}

fn pane(id: &str, tab: &str) -> Value {
    let ws = id.split(':').next().unwrap();
    json!({"pane_id": id, "terminal_id": format!("term_{}", id.replace(':', "_")), "workspace_id": ws,
           "tab_id": tab, "focused": false, "agent_status": "unknown", "revision": 0})
}

/// Workspace w1: tab w1:t1 with w1:p1, w1:p2, w1:p4 (its tree is in each
/// test's `layout.export` answer), tab w1:t2 with w1:p3 alone. Workspace
/// w2: tab w2:t1 with w2:p1 alone.
fn session() -> SessionSnapshot {
    let tab = |id: &str, ws: &str, n: u32, count: u32| {
        json!({"tab_id": id, "workspace_id": ws, "number": n, "label": n.to_string(), "focused": false,
               "pane_count": count, "agent_status": "unknown"})
    };
    let workspace = |id: &str, n: u32, active: &str| {
        json!({"workspace_id": id, "number": n, "label": id, "focused": n == 1, "pane_count": 1,
               "tab_count": 1, "active_tab_id": active, "agent_status": "unknown"})
    };
    serde_json::from_value(json!({
        "version": "0.9.5", "protocol": 22,
        "focused_workspace_id": "w1", "focused_tab_id": "w1:t1", "focused_pane_id": "w1:p1",
        "workspaces": [workspace("w1", 1, "w1:t1"), workspace("w2", 2, "w2:t1")],
        "tabs": [tab("w1:t1", "w1", 1, 3), tab("w1:t2", "w1", 2, 1), tab("w2:t1", "w2", 1, 1)],
        "panes": [pane("w1:p1", "w1:t1"), pane("w1:p2", "w1:t1"), pane("w1:p4", "w1:t1"),
                  pane("w1:p3", "w1:t2"), pane("w2:p1", "w2:t1")],
        "layouts": [], "agents": []
    }))
    .expect("a Herdr v0.9.5 session snapshot")
}

fn leaf(id: &str) -> Value {
    json!({"type": "pane", "pane_id": id})
}

fn split(direction: &str, first: Value, second: Value) -> Value {
    json!({"type": "split", "direction": direction, "ratio": 0.5, "first": first, "second": second})
}

/// w1:t1 as `w1:p1 | (w1:p2 / w1:p4)`.
fn t1() -> Answer {
    Answer::Ok(split("right", leaf("w1:p1"), split("down", leaf("w1:p2"), leaf("w1:p4"))))
}

/// w1:t1 as `(w1:p1 | w1:p2) / w1:p4`.
fn t1_side_by_side() -> Answer {
    Answer::Ok(split("down", split("right", leaf("w1:p1"), leaf("w1:p2")), leaf("w1:p4")))
}

fn layout(tab: &str) -> Value {
    let ws = tab.split(':').next().unwrap();
    json!({"workspace_id": ws, "tab_id": tab, "zoomed": false, "area": {"x": 0, "y": 0, "width": 120, "height": 40},
           "focused_pane_id": "", "panes": [], "splits": []})
}

/// Herdr moved `previous` (now `now`, in `tab`); `extra` adds fields such
/// as `closed_tab_id` or `created_tab`.
fn moved(previous: &str, now: &str, tab: &str, extra: Value) -> Answer {
    let mut v = json!({"changed": true, "previous_pane_id": previous,
                       "previous_workspace_id": previous.split(':').next().unwrap(),
                       "previous_tab_id": "", "pane": pane(now, tab), "target_layout": layout(tab),
                       "focused_pane_id": ""});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    Answer::Ok(v)
}

/// Herdr did not move the pane (`reason`).
fn unmoved(id: &str, tab: &str, reason: &str) -> Answer {
    Answer::Ok(json!({"changed": false, "reason": reason, "previous_pane_id": id,
                      "previous_workspace_id": id.split(':').next().unwrap(), "previous_tab_id": tab,
                      "pane": pane(id, tab), "target_layout": layout(tab), "focused_pane_id": ""}))
}

fn swapped(a: &str, b: &str) -> Answer {
    Answer::Ok(json!({"changed": true, "source_pane_id": a, "target_pane_id": b, "focused_pane_id": a,
                      "layout": layout("w1:t1")}))
}

fn unswapped(a: &str, b: &str, reason: &str) -> Answer {
    Answer::Ok(json!({"changed": false, "reason": reason, "source_pane_id": a, "target_pane_id": b,
                      "focused_pane_id": a, "layout": layout("w1:t1")}))
}

fn to_tab(tab: &str, beside: Option<&str>, split: &str) -> Value {
    let mut v = json!({"type": "tab", "tab_id": tab, "split": split});
    if let Some(b) = beside {
        v["target_pane_id"] = json!(b);
    }
    v
}

fn new_tab(ws: &str) -> Value {
    json!({"type": "new_tab", "workspace_id": ws})
}

/// Runs `pane.move` (protocol input `input`) against the script; returns
/// the calls sent and the outcome. Every scripted answer must be used.
fn perform(input: Value, script: Vec<Answer>) -> (Vec<Value>, Result<R, ApiError>) {
    let herdr = Herdr {
        script: RefCell::new(script.into()),
        sent: RefCell::new(Vec::new()),
    };
    let cmd: PaneMove = serde_json::from_value(input).expect("a pane.move input");
    let out = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(run(&herdr, &session(), cmd));
    assert!(herdr.script.borrow().is_empty(), "answers left over");
    (herdr.sent.into_inner(), out)
}

fn ok(pane_id: &str) -> Result<R, ApiError> {
    Ok(R::PaneMoved(PaneMoved {
        pane_id: pane_id.into(),
    }))
}

/// `(code, retry, details.placed, details.herdr_code)` of a failure.
fn failure(out: Result<R, ApiError>) -> (ApiErrorCode, Retry, Option<String>, Option<String>) {
    let e = out.expect_err("a failure");
    let detail = |k: &str| {
        e.details
            .as_ref()
            .and_then(|d| d.get(k))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    (e.code.clone(), e.retry.clone(), detail("placed"), detail("herdr_code"))
}

fn conflict(placed: Option<&str>, herdr_code: Option<&str>) -> (ApiErrorCode, Retry, Option<String>, Option<String>) {
    (
        ApiErrorCode::LayoutConflict,
        Retry::AfterResync,
        placed.map(str::to_owned),
        herdr_code.map(str::to_owned),
    )
}

fn invalid() -> (ApiErrorCode, Retry, Option<String>, Option<String>) {
    (ApiErrorCode::Unknown("invalid_input".into()), Retry::UserAction, None, None)
}

fn unknown() -> (ApiErrorCode, Retry, Option<String>, Option<String>) {
    (ApiErrorCode::OutcomeUnknown, Retry::Never, None, None)
}

// ---------------------------------------------------------------------------
// Another tab

#[test]
fn other_tab_left_is_a_move_to_the_right_then_a_swap() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}}),
        vec![
            moved("w1:p3", "w1:p3", "w1:t1", json!({"closed_tab_id": "w1:t2"})),
            swapped("w1:p3", "w1:p1"),
        ],
    );
    assert_eq!(
        sent,
        vec![
            json!(["pane.move", "w1:p3", to_tab("w1:t1", Some("w1:p1"), "right")]),
            json!(["pane.swap", "w1:p3", "w1:p1"]),
        ]
    );
    assert_eq!(out, ok("w1:p3"));
}

#[test]
fn other_workspace_up_swaps_the_pane_under_its_new_id() {
    // A move into another workspace gives the pane a new ID there.
    let (sent, out) = perform(
        json!({"pane_id": "w2:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p2", "direction": "up"}}),
        vec![
            moved("w2:p1", "w1:p5", "w1:t1", json!({"closed_tab_id": "w2:t1", "closed_workspace_id": "w2"})),
            swapped("w1:p5", "w1:p2"),
        ],
    );
    assert_eq!(
        sent,
        vec![
            json!(["pane.move", "w2:p1", to_tab("w1:t1", Some("w1:p2"), "down")]),
            json!(["pane.swap", "w1:p5", "w1:p2"]),
        ]
    );
    assert_eq!(out, ok("w1:p5"));
}

#[test]
fn other_tab_left_whose_move_is_refused_sends_no_swap() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}}),
        vec![unmoved("w1:p3", "w1:t2", "zoomed_tab")],
    );
    assert_eq!(sent.len(), 1);
    assert_eq!(failure(out), conflict(None, None));
}

#[test]
fn other_tab_left_whose_swap_fails_leaves_the_pane_right_of_the_target() {
    let left = json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}});
    let first = || moved("w1:p3", "w1:p3", "w1:t1", json!({"closed_tab_id": "w1:t2"}));
    // Refused: the target was closed or moved away in between.
    let (sent, out) = perform(left.clone(), vec![first(), unswapped("w1:p3", "w1:p1", "not_found")]);
    assert_eq!(sent.len(), 2);
    assert_eq!(failure(out), conflict(Some("right"), None));
    let (_, out) = perform(left.clone(), vec![first(), unswapped("w1:p3", "w1:p1", "cross_tab")]);
    assert_eq!(failure(out), conflict(Some("right"), None));
    // An error response, and a request that never left.
    let (_, out) = perform(left.clone(), vec![first(), Answer::Err("pane_layout_unavailable")]);
    assert_eq!(failure(out), conflict(Some("right"), Some("pane_layout_unavailable")));
    let (_, out) = perform(left.clone(), vec![first(), Answer::Offline]);
    assert_eq!(failure(out), conflict(Some("right"), None));
    // Sent without an answer: it may have swapped.
    let (_, out) = perform(left, vec![first(), Answer::Unanswered]);
    assert_eq!(failure(out), unknown());
}

#[test]
fn other_tab_up_whose_swap_fails_leaves_the_pane_below_the_target() {
    let (_, out) = perform(
        json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "up"}}),
        vec![moved("w1:p3", "w1:p3", "w1:t1", json!({})), unswapped("w1:p3", "w1:p1", "not_found")],
    );
    assert_eq!(failure(out), conflict(Some("down"), None));
}

// ---------------------------------------------------------------------------
// The pane's own tab

#[test]
fn own_tab_right_goes_through_a_new_tab_and_back() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p4", "direction": "down"}}),
        vec![
            t1(),
            // The new tab is the workspace's next tab number, labelled with
            // its position.
            moved("w1:p1", "w1:p1", "w1:t3", json!({"created_tab": {"tab_id": "w1:t3", "workspace_id": "w1",
                "number": 3, "label": "3", "focused": false, "pane_count": 1, "agent_status": "unknown"}})),
            moved("w1:p1", "w1:p1", "w1:t1", json!({"closed_tab_id": "w1:t3"})),
        ],
    );
    assert_eq!(
        sent,
        vec![
            json!(["layout.export", "w1:t1"]),
            json!(["pane.move", "w1:p1", new_tab("w1")]),
            json!(["pane.move", "w1:p1", to_tab("w1:t1", Some("w1:p4"), "down")]),
        ]
    );
    assert_eq!(out, ok("w1:p1"));
}

#[test]
fn own_tab_left_goes_through_a_new_tab_back_to_the_right_then_swaps() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p4", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}}),
        vec![
            t1(),
            moved("w1:p4", "w1:p4", "w1:t3", json!({})),
            moved("w1:p4", "w1:p4", "w1:t1", json!({"closed_tab_id": "w1:t3"})),
            swapped("w1:p4", "w1:p1"),
        ],
    );
    assert_eq!(
        sent,
        vec![
            json!(["layout.export", "w1:t1"]),
            json!(["pane.move", "w1:p4", new_tab("w1")]),
            json!(["pane.move", "w1:p4", to_tab("w1:t1", Some("w1:p1"), "right")]),
            json!(["pane.swap", "w1:p4", "w1:p1"]),
        ]
    );
    assert_eq!(out, ok("w1:p4"));
}

#[test]
fn own_tab_whose_first_move_is_refused_sends_nothing_more() {
    // A zoomed tab is not left.
    let (sent, out) = perform(
        json!({"pane_id": "w1:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p4", "direction": "right"}}),
        vec![t1(), unmoved("w1:p1", "w1:t1", "zoomed_tab")],
    );
    assert_eq!(sent.len(), 2);
    assert_eq!(failure(out), conflict(None, None));
}

#[test]
fn own_tab_whose_move_back_fails_moves_the_pane_into_its_tab() {
    let right = json!({"pane_id": "w1:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p4", "direction": "right"}});
    let out_of = || moved("w1:p1", "w1:p1", "w1:t3", json!({}));
    // The target was closed in between: Herdr places the pane in its tab.
    let (sent, out) = perform(
        right.clone(),
        vec![
            t1(),
            out_of(),
            Answer::Err("target_pane_not_found"),
            moved("w1:p1", "w1:p1", "w1:t1", json!({"closed_tab_id": "w1:t3"})),
        ],
    );
    assert_eq!(
        sent[2..],
        [
            json!(["pane.move", "w1:p1", to_tab("w1:t1", Some("w1:p4"), "right")]),
            json!(["pane.move", "w1:p1", to_tab("w1:t1", None, "right")]),
        ]
    );
    assert_eq!(failure(out), conflict(Some("own_tab"), Some("target_pane_not_found")));
    // The tab was zoomed in between: neither move enters it, the pane stays
    // alone in the new tab.
    let (sent, out) = perform(
        right.clone(),
        vec![t1(), out_of(), unmoved("w1:p1", "w1:t3", "zoomed_tab"), unmoved("w1:p1", "w1:t3", "zoomed_tab")],
    );
    assert_eq!(sent.len(), 4);
    assert_eq!(failure(out), conflict(Some("new_tab"), None));
    // The tab is gone.
    let (_, out) = perform(
        right.clone(),
        vec![t1(), out_of(), Answer::Err("tab_not_found"), Answer::Err("tab_not_found")],
    );
    assert_eq!(failure(out), conflict(Some("new_tab"), Some("tab_not_found")));
    // The move back was sent without an answer: nothing more is sent.
    let (sent, out) = perform(right.clone(), vec![t1(), out_of(), Answer::Unanswered]);
    assert_eq!(sent.len(), 3);
    assert_eq!(failure(out), unknown());
    // The move into its tab was sent without an answer.
    let (_, out) = perform(
        right,
        vec![t1(), out_of(), Answer::Err("target_pane_not_found"), Answer::Unanswered],
    );
    assert_eq!(failure(out), unknown());
}

#[test]
fn own_tab_left_whose_move_back_fails_sends_no_swap() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p4", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "up"}}),
        vec![
            t1(),
            moved("w1:p4", "w1:p4", "w1:t3", json!({})),
            Answer::Err("target_pane_not_found"),
            moved("w1:p4", "w1:p4", "w1:t1", json!({"closed_tab_id": "w1:t3"})),
        ],
    );
    assert_eq!(sent.len(), 4);
    assert_eq!(failure(out), conflict(Some("own_tab"), Some("target_pane_not_found")));
}

#[test]
fn own_tab_left_whose_swap_fails_leaves_the_pane_right_of_the_target() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p4", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}}),
        vec![
            t1(),
            moved("w1:p4", "w1:p4", "w1:t3", json!({})),
            moved("w1:p4", "w1:p4", "w1:t1", json!({"closed_tab_id": "w1:t3"})),
            unswapped("w1:p4", "w1:p1", "not_found"),
        ],
    );
    assert_eq!(sent.len(), 4);
    assert_eq!(failure(out), conflict(Some("right"), None));
}

// ---------------------------------------------------------------------------
// The pane and the target are the two leaves of one split

/// `pane` dropped on the `direction` side of `beside` in w1:t1 (`tree`):
/// the tree is read, then one swap of the two.
fn one_swap(tree: Answer, pane: &str, beside: &str, direction: &str) {
    let (sent, out) = perform(
        json!({"pane_id": pane, "destination": {"tab_id": "w1:t1", "beside_pane_id": beside, "direction": direction}}),
        vec![tree, swapped(pane, beside)],
    );
    assert_eq!(
        sent,
        vec![json!(["layout.export", "w1:t1"]), json!(["pane.swap", pane, beside])]
    );
    assert_eq!(out, ok(pane));
}

#[test]
fn sibling_right_is_one_swap() {
    one_swap(t1_side_by_side(), "w1:p1", "w1:p2", "right");
}

#[test]
fn sibling_left_is_one_swap() {
    one_swap(t1_side_by_side(), "w1:p2", "w1:p1", "left");
}

#[test]
fn sibling_down_is_one_swap() {
    one_swap(t1(), "w1:p2", "w1:p4", "down");
}

#[test]
fn sibling_up_is_one_swap() {
    one_swap(t1(), "w1:p4", "w1:p2", "up");
}

/// `pane` dropped on the `direction` side of `beside` in w1:t1 (`tree`) is
/// composed: out into a new tab, back beside the target, and for left and
/// up the swap.
fn composed(tree: Answer, pane: &str, beside: &str, direction: &str) {
    let first = matches!(direction, "left" | "up");
    let back = match direction {
        "left" | "right" => "right",
        _ => "down",
    };
    let mut script = vec![
        tree,
        moved(pane, pane, "w1:t3", json!({})),
        moved(pane, pane, "w1:t1", json!({"closed_tab_id": "w1:t3"})),
    ];
    let mut calls = vec![
        json!(["layout.export", "w1:t1"]),
        json!(["pane.move", pane, new_tab("w1")]),
        json!(["pane.move", pane, to_tab("w1:t1", Some(beside), back)]),
    ];
    if first {
        script.push(swapped(pane, beside));
        calls.push(json!(["pane.swap", pane, beside]));
    }
    let (sent, out) = perform(
        json!({"pane_id": pane, "destination": {"tab_id": "w1:t1", "beside_pane_id": beside, "direction": direction}}),
        script,
    );
    assert_eq!(sent, calls, "{pane} {direction} of {beside}");
    assert_eq!(out, ok(pane));
}

#[test]
fn siblings_dropped_across_their_split_are_composed() {
    // w1:p2 and w1:p4 are stacked; w1:p1 and w1:p2 side by side.
    composed(t1(), "w1:p2", "w1:p4", "right");
    composed(t1(), "w1:p4", "w1:p2", "left");
    composed(t1_side_by_side(), "w1:p1", "w1:p2", "down");
    composed(t1_side_by_side(), "w1:p2", "w1:p1", "up");
}

#[test]
fn a_target_that_is_not_the_sibling_is_composed() {
    // w1:p4's sibling is w1:p2, not w1:p1.
    composed(t1(), "w1:p4", "w1:p1", "right");
    composed(t1(), "w1:p4", "w1:p1", "left");
    // w1:p4's sibling is the split holding w1:p1 and w1:p2.
    composed(t1_side_by_side(), "w1:p1", "w1:p4", "down");
}

#[test]
fn a_sibling_that_is_a_split_is_composed() {
    // w1:p1's sibling is the split holding w1:p2 and w1:p4, along the drop's
    // axis.
    composed(t1(), "w1:p1", "w1:p2", "right");
    composed(t1(), "w1:p1", "w1:p2", "left");
    composed(t1(), "w1:p2", "w1:p1", "left");
    // w1:p4's sibling is the split holding w1:p1 and w1:p2.
    composed(t1_side_by_side(), "w1:p4", "w1:p1", "up");
}

#[test]
fn a_failed_sibling_swap_is_the_swaps_own_error() {
    let swap = |answer: Answer| {
        let (sent, out) = perform(
            json!({"pane_id": "w1:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p2", "direction": "right"}}),
            vec![t1_side_by_side(), answer],
        );
        assert_eq!(
            sent,
            vec![json!(["layout.export", "w1:t1"]), json!(["pane.swap", "w1:p1", "w1:p2"])]
        );
        failure(out)
    };
    // One of the two was closed in between.
    assert_eq!(
        swap(unswapped("w1:p1", "w1:p2", "not_found")),
        (ApiErrorCode::TargetStale, Retry::AfterResync, None, None)
    );
    // One of the two left the tab in between.
    assert_eq!(swap(unswapped("w1:p1", "w1:p2", "cross_tab")), conflict(None, None));
    assert_eq!(
        swap(Answer::Err("pane_not_found")),
        (ApiErrorCode::TargetStale, Retry::AfterResync, None, Some("pane_not_found".into()))
    );
    assert_eq!(swap(Answer::Unanswered), unknown());
    assert_eq!(
        swap(Answer::Offline),
        (ApiErrorCode::RuntimeOffline, Retry::Safe, None, None)
    );
}

// ---------------------------------------------------------------------------
// Guards

#[test]
fn a_pane_already_on_that_side_of_the_target_is_home() {
    // Only the tree is read; the answer is the pane's own ID.
    for (tree, pane, beside, direction) in [
        (t1(), "w1:p4", "w1:p2", "down"),
        (t1(), "w1:p2", "w1:p4", "up"),
        (t1_side_by_side(), "w1:p2", "w1:p1", "right"),
        (t1_side_by_side(), "w1:p1", "w1:p2", "left"),
    ] {
        let (sent, out) = perform(
            json!({"pane_id": pane, "destination": {"tab_id": "w1:t1", "beside_pane_id": beside, "direction": direction}}),
            vec![tree],
        );
        assert_eq!(sent, vec![json!(["layout.export", "w1:t1"])], "{pane} {direction} of {beside}");
        assert_eq!(out, ok(pane));
    }
}

#[test]
fn a_pane_alone_in_its_tab_moved_into_that_tab_stays() {
    let (sent, out) = perform(json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t2"}}), vec![]);
    assert!(sent.is_empty());
    assert_eq!(out, ok("w1:p3"));
    let (sent, out) = perform(
        json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t2", "beside_pane_id": "w1:p3", "direction": "right"}}),
        vec![],
    );
    assert!(sent.is_empty());
    assert_eq!(failure(out), invalid());
}

#[test]
fn a_pane_beside_itself_is_invalid() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p1", "destination": {"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "left"}}),
        vec![],
    );
    assert!(sent.is_empty());
    assert_eq!(failure(out), invalid());
}

#[test]
fn left_and_up_need_a_pane_to_be_beside() {
    let (sent, out) = perform(
        json!({"pane_id": "w1:p3", "destination": {"tab_id": "w1:t1", "direction": "up"}}),
        vec![],
    );
    assert!(sent.is_empty());
    assert_eq!(failure(out), invalid());
}

/// What Herdr does itself is one `pane.move`, as before the compositions.
#[test]
fn moves_herdr_places_itself_are_one_command() {
    let cases = [
        (
            json!({"tab_id": "w1:t1", "beside_pane_id": "w1:p1", "direction": "down"}),
            json!(["pane.move", "w1:p3", to_tab("w1:t1", Some("w1:p1"), "down")]),
        ),
        (
            json!({"tab_id": "w1:t1"}),
            json!(["pane.move", "w1:p3", to_tab("w1:t1", None, "right")]),
        ),
        (json!({"new_tab_in": "w1"}), json!(["pane.move", "w1:p3", new_tab("w1")])),
        (
            json!({"new_workspace": true}),
            json!(["pane.move", "w1:p3", {"type": "new_workspace"}]),
        ),
    ];
    for (destination, call) in cases {
        let (sent, out) = perform(
            json!({"pane_id": "w1:p3", "destination": destination}),
            vec![moved("w1:p3", "w1:p3", "w1:t1", json!({}))],
        );
        assert_eq!(sent, vec![call]);
        assert_eq!(out, ok("w1:p3"));
    }
}

#[test]
fn moves_into_another_workspace_are_one_command_under_the_new_id() {
    // Observed on Herdr 0.9.5 (`focus: false`): a tab or a new tab of
    // another workspace of the same server is one `pane.move`. The pane gets
    // the next pane ID of that workspace (the terminal is the same one, and
    // the old ID still names it); the answer carries the source tab's layout
    // while panes stay in it (`source_layout`), `created_tab` for a new tab,
    // `closed_tab_id` for the tab its last pane left and
    // `closed_workspace_id` as well when that was the workspace's last tab.
    // The command answers with the new ID.
    let cases = [
        (
            json!({"new_tab_in": "w2"}),
            json!(["pane.move", "w1:p2", new_tab("w2")]),
            moved("w1:p2", "w2:p2", "w2:t2", json!({
                "source_layout": layout("w1:t1"),
                "created_tab": {"tab_id": "w2:t2", "workspace_id": "w2", "number": 2, "label": "2",
                                "focused": false, "pane_count": 1, "agent_status": "unknown"}})),
            "w2:p2",
        ),
        (
            json!({"tab_id": "w2:t1"}),
            json!(["pane.move", "w1:p3", to_tab("w2:t1", None, "right")]),
            moved("w1:p3", "w2:p3", "w2:t1", json!({"closed_tab_id": "w1:t2"})),
            "w2:p3",
        ),
        (
            json!({"tab_id": "w2:t1", "beside_pane_id": "w2:p1", "direction": "down"}),
            json!(["pane.move", "w1:p1", to_tab("w2:t1", Some("w2:p1"), "down")]),
            moved("w1:p1", "w2:p4", "w2:t1", json!({"closed_tab_id": "w1:t1", "closed_workspace_id": "w1"})),
            "w2:p4",
        ),
    ];
    for (destination, call, answer, now) in cases {
        let pane_id = call[1].clone();
        let (sent, out) = perform(json!({"pane_id": pane_id, "destination": destination}), vec![answer]);
        assert_eq!(sent, vec![call]);
        assert_eq!(out, ok(now));
    }
}

#[test]
fn a_zoomed_tab_on_either_side_of_a_move_into_another_workspace_moves_nothing() {
    // Observed on Herdr 0.9.5: a zoomed destination tab (with or without a
    // target pane) and a zoomed source tab both answer `changed: false`,
    // `zoomed_tab`; the pane keeps its ID and place.
    let cases = [
        (json!({"tab_id": "w2:t1", "beside_pane_id": "w2:p1", "direction": "right"}),
         json!(["pane.move", "w1:p3", to_tab("w2:t1", Some("w2:p1"), "right")])),
        (json!({"tab_id": "w2:t1"}), json!(["pane.move", "w1:p3", to_tab("w2:t1", None, "right")])),
        (json!({"new_tab_in": "w2"}), json!(["pane.move", "w1:p3", new_tab("w2")])),
    ];
    for (destination, call) in cases {
        let (sent, out) = perform(json!({"pane_id": "w1:p3", "destination": destination}),
                                  vec![unmoved("w1:p3", "w1:t2", "zoomed_tab")]);
        assert_eq!(sent, vec![call]);
        assert_eq!(failure(out), conflict(None, None));
    }
}
