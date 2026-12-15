//! A task whose run is over while its record does not say how it ended
//! (`ended`, 03.03 §7.1), in Claude Code: a foreground `Agent` call whose
//! result names a status word the reader does not know.
//!
//! Every record here is CONSTRUCTED with invented text and ids, in the shape
//! of a foreground `Agent` result (`toolUseResult {status, agentId,
//! agentType, content, totalDurationMs, totalTokens, totalToolUseCount}`).
//! A result that carries the run's totals was written when the run returned;
//! that such a result can carry a word the reader does not know is inferred.
//! A teammate's launch (`teammate_spawned`) was observed in a test session
//! (2.1.346, structure only): its result carries no totals.

use serde_json::{json, Value};
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

const AT: &str = "2026-01-01T00:00:00.000Z";
const LATER: &str = "2026-01-01T00:01:21.000Z";

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn cc(uuid: &str, parent: Option<&str>, ts: &str, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// An `Agent` call (`toolu_fg`) with `input`, started at `AT`, and its
/// result `tur` at `LATER`.
fn read(input: Value, tur: Value) -> Follower {
    let recs = vec![
        cc("u1", None, AT, json!({"type":"user","origin":{"kind":"human"},"permissionMode":"default","message":{"role":"user","content":"explore the parser"}})),
        cc("a1", Some("u1"), AT, json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_fg","name":"Agent","input": input}]}})),
        cc("r1", Some("a1"), LATER, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_fg","content":[{"type":"text","text":"Invented findings."}]}]},
            "toolUseResult": tur})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    read_all(&path, claude::factory).unwrap()
}

/// A foreground `Agent` call (agent `ag-81`) whose result has `status`
/// and, with `totals`, the run's totals.
fn foreground(status: &str, totals: bool) -> Follower {
    let mut tur = json!({"status": status, "agentId": "ag-81", "agentType": "Explore", "content": [{"type": "text", "text": "Invented findings."}]});
    if totals {
        tur["totalDurationMs"] = json!(81234);
        tur["totalTokens"] = json!(10);
        tur["totalToolUseCount"] = json!(2);
    }
    read(json!({"description":"Explore the parser","prompt":"look","subagent_type":"Explore"}), tur)
}

fn task(f: &Follower) -> Task {
    f.projection().facts().tasks.get("toolu_fg").unwrap_or_else(|| panic!("no task: {:?}", f.projection().facts().tasks)).clone()
}

fn call(f: &Follower) -> ToolCall {
    match &f.projection().item("t:toolu_fg").expect("the call").body {
        ItemBody::ToolCall(t) => (**t).clone(),
        other => panic!("t:toolu_fg is {}", other.kind()),
    }
}

#[test]
fn a_word_not_known_with_the_runs_totals_ends_the_task_with_no_outcome() {
    let f = foreground("a_word_not_known", true);
    let t = task(&f);
    assert_eq!((t.state, t.started_at.as_deref(), t.ended_at.as_deref()), (TaskState::Ended, Some(AT), Some(LATER)));
    assert_eq!(call(&f).duration_ms, Some(81234), "the run's duration stays on the call");
}

#[test]
fn a_word_not_known_without_totals_leaves_the_task_running() {
    let f = foreground("a_word_not_known", false);
    let t = task(&f);
    assert_eq!((t.state, t.ended_at), (TaskState::Running, None));
}

#[test]
fn a_teammate_launch_with_totals_leaves_the_task_running() {
    // A launch word: the work goes on as a team member, whatever keys its
    // result has.
    let f = foreground("teammate_spawned", true);
    let t = task(&f);
    assert_eq!((t.state, t.ended_at), (TaskState::Running, None));
}

#[test]
fn a_teammate_launch_as_observed_leaves_the_task_running() {
    // The call names the team and the teammate; the result's keys as
    // observed (in-process teammate), values invented.
    let input = json!({"description":"Say hi","prompt":"Invented task.","subagent_type":"general-purpose","name":"helper","team_name":"team-1"});
    let tur = json!({"status":"teammate_spawned","prompt":"Invented task.","agentId":"ahelper-0123456789abcdef","agent_id":"ahelper-0123456789abcdef",
        "resolvedModel":"model-x","teammate_id":"helper@team-1","agent_type":"general-purpose","model":"model-x","name":"helper","color":"blue",
        "tmux_session_name":"in-process","tmux_window_name":"in-process","tmux_pane_id":"in-process","team_name":"team-1",
        "is_splitpane":false,"plan_mode_required":false,"outputFile":"/tmp/example/ahelper-0123456789abcdef.output"});
    let f = read(input, tur);
    let t = task(&f);
    assert_eq!((t.state, t.ended_at), (TaskState::Running, None));
}

#[test]
fn the_agents_own_word_ended_ends_the_task_without_totals() {
    // The agent says the run ended and not how: a word the reader knows.
    let f = foreground("ended", false);
    let t = task(&f);
    assert_eq!((t.state, t.ended_at.as_deref()), (TaskState::Ended, Some(LATER)));
}
