//! Codex goals (`/goal`) in every state, on fixtures in the shape Codex
//! 0.170 and 0.172 wrote in a test session (a separate CODEX_HOME, trivial
//! goals) and the earlier camelCase records of 0.135 / 0.155 (shape only).
//! CONSTRUCTED: the observed structure with invented text; nothing is
//! copied from a session.

use serde_json::{json, Value};
use yahui_agents::{codex, read_all, Follower};
use yahui_protocol::agent::*;

const TS: &str = "2026-01-01T00:00:00.000Z";

fn r(t: &str, p: Value) -> Value {
    json!({"timestamp": TS, "type": t, "payload": p})
}

fn meta(version: &str) -> Value {
    r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-0000000000a1","timestamp":TS,"cwd":"/w","originator":"codex-tui","cli_version":version,"source":"cli","model_provider":"openai","history_mode":"paginated"}))
}

/// The harness message `/goal` leaves (the command's only record).
fn user_goal(lines: &str) -> Value {
    r("response_item", json!({"type":"message","id":"msg_1","role":"user","content":[{"type":"input_text","text":format!("<codex_internal_context source=\"user_goal\">\n{lines}\n</codex_internal_context>")}],
        "internal_chat_message_metadata_passthrough":{"turn_id":"auto-compact-0","content_item_kinds":["user.goal"],"content_item_metadata":[{"provenance":{"type":"harness","hook":false}}]}}))
}

fn goal(status: &str, tokens: u64, secs: u64) -> Value {
    json!({"threadId":"th","objective":"Say the word fig once.","status":status,"tokensUsed":tokens,"timeUsedSeconds":secs,"createdAt":1,"updatedAt":2})
}

fn updated(g: Value) -> Value {
    r("event_msg", json!({"type":"thread_goal_updated","threadId":"th","goal":g}))
}

/// A goal turn: started, the objective given to the model, the model's
/// `tools.update_goal({status})` in code mode and its result, the end.
fn goal_turn(turn: &str, status: &str) -> Vec<Value> {
    vec![
        r("event_msg", json!({"type":"task_started","turn_id":turn,"started_at":1,"model_context_window":258400})),
        r("response_item", json!({"type":"function_call_output","id":"fco_1","name":"goal_objective","namespace":"agent","output":"Say the word fig once."})),
        r("response_item", json!({"type":"message","id":"msg_2","role":"user","content":[{"type":"input_text","text":"<codex_internal_context source=\"goal\">\nContinue working toward the active thread goal.\n</codex_internal_context>"}]})),
        r("event_msg", json!({"type":"item_completed","thread_id":"th","turn_id":turn,"item":{"type":"AgentMessage","id":format!("m-{turn}"),"content":[{"type":"Text","text":"fig"}],"phase":"final_answer"}})),
        r("response_item", json!({"type":"custom_tool_call","id":"ctc_1","status":"completed","call_id":format!("call-{turn}"),"name":"exec","input":format!("const r = await tools.update_goal({{status:\"{status}\"}}); text(r);\n")})),
        r("response_item", json!({"type":"custom_tool_call_output","id":"ctco_1","call_id":format!("call-{turn}"),"output":[
            {"type":"input_text","text":"Script completed\nWall time 0.1 seconds\nOutput:\n"},
            {"type":"input_text","text":json!({"goal":goal(status, 15971, 2),"remainingTokens":null}).to_string()}]})),
        r("event_msg", json!({"type":"task_complete","turn_id":turn,"duration_ms":4000})),
    ]
}

fn read(records: &[Value]) -> Follower {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-0000000000a1.jsonl");
    std::fs::write(&path, records.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let s = f.stats();
    assert!(s.unsupported.is_empty() && s.malformed == 0, "{s:?}");
    f
}

fn the_goal(f: &Follower) -> Option<Goal> {
    f.projection().facts().goal.clone()
}

/// The `/goal …` command rows, in order: their arguments.
fn commands(f: &Follower) -> Vec<String> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::Command(c) if c.name == "/goal" => Some(c.args.clone().unwrap_or_default()),
            _ => None,
        })
        .collect()
}

fn set() -> Vec<Value> {
    vec![
        meta("0.172.0"),
        user_goal("User set the goal: \"Say the word fig once.\"\nUser set goal status: \"active\"."),
        updated(goal("active", 0, 0)),
    ]
}

#[test]
fn set_goal_is_active_and_its_command_shows() {
    let f = read(&set());
    let g = the_goal(&f).expect("goal");
    assert_eq!(g.status, GoalStatus::Active);
    assert_eq!(g.objective.as_deref(), Some("Say the word fig once."));
    assert_eq!(g.tokens_used, Some(0));
    assert_eq!(g.time_used_s, Some(0));
    assert_eq!(commands(&f), vec!["Say the word fig once.".to_owned()]);
    // The command is a turn of its own, ended (no Working row under it).
    let it = f.projection().items_in_order().into_iter().find(|i| matches!(i.body, ItemBody::Command(_))).unwrap();
    let turn = f.projection().turn(it.turn_id.as_ref().unwrap().as_str()).unwrap();
    assert_eq!(turn.state, TurnState::Ended);
    assert_eq!(turn.origin.as_ref().and_then(|o| o.item_id.as_ref()), Some(&it.id));
}

#[test]
fn model_completes_the_goal_through_its_tool() {
    let mut recs = set();
    recs.extend(goal_turn("t1", "complete"));
    let f = read(&recs);
    let g = the_goal(&f).expect("goal");
    assert_eq!(g.status, GoalStatus::Met);
    assert_eq!(g.tokens_used, Some(15971));
    assert_eq!(g.time_used_s, Some(2));
}

#[test]
fn model_reports_the_goal_blocked_through_its_tool() {
    let mut recs = set();
    recs.extend(goal_turn("t1", "blocked"));
    let f = read(&recs);
    assert_eq!(the_goal(&f).expect("goal").status, GoalStatus::Blocked);
}

#[test]
fn user_pause_and_resume() {
    let mut recs = set();
    recs.push(user_goal("User set goal status: \"paused\"."));
    recs.push(updated(goal("paused", 6823, 2)));
    let f = read(&recs);
    assert_eq!(the_goal(&f).expect("goal").status, GoalStatus::Paused);
    assert_eq!(the_goal(&f).unwrap().tokens_used, Some(6823));
    recs.push(user_goal("User set goal status: \"active\"."));
    recs.push(updated(goal("active", 6823, 2)));
    let f = read(&recs);
    assert_eq!(the_goal(&f).expect("goal").status, GoalStatus::Active);
    assert_eq!(commands(&f), vec!["Say the word fig once.".to_owned(), "pause".into(), "resume".into()]);
}

#[test]
fn cleared_goal_is_gone() {
    let mut recs = set();
    recs.extend(goal_turn("t1", "complete"));
    recs.push(user_goal("User cleared the goal."));
    let f = read(&recs);
    assert_eq!(the_goal(&f), None);
    assert_eq!(commands(&f).last().map(String::as_str), Some("clear"));
}

#[test]
fn replaced_goal_is_the_new_one() {
    let mut recs = set();
    recs.extend(goal_turn("t1", "complete"));
    recs.push(user_goal("User cleared the goal."));
    recs.push(user_goal("User set the goal: \"Name a \"green\" fruit.\nThen stop.\"\nUser set goal status: \"active\"."));
    recs.push(updated(json!({"threadId":"th","objective":"Name a \"green\" fruit.\nThen stop.","status":"active","tokensUsed":0,"timeUsedSeconds":0})));
    let f = read(&recs);
    let g = the_goal(&f).expect("goal");
    assert_eq!(g.status, GoalStatus::Active);
    assert_eq!(g.objective.as_deref(), Some("Name a \"green\" fruit.\nThen stop."));
    assert_eq!(commands(&f)[1..], ["clear".to_owned(), "Name a \"green\" fruit.\nThen stop.".to_owned()]);
}

/// Not observed (inferred from Codex's goals database, whose statuses are
/// active, paused, blocked, usage_limited, budget_limited, complete): the
/// limits stop a goal by Codex itself, written like a pause; both
/// spellings are read.
#[test]
fn budget_and_usage_limits_stop_the_goal() {
    for (word, want) in [
        ("budget_limited", GoalStatus::BudgetLimited),
        ("budgetLimited", GoalStatus::BudgetLimited),
        ("usage_limited", GoalStatus::UsageLimited),
        ("usageLimited", GoalStatus::UsageLimited),
    ] {
        let mut recs = set();
        let mut g = goal(word, 50000, 300);
        g["tokenBudget"] = json!(50000);
        recs.push(updated(g));
        let f = read(&recs);
        let g = the_goal(&f).expect("goal");
        assert_eq!(g.status, want, "{word}");
        assert_eq!(g.token_budget, Some(50000));
    }
}

/// Codex 0.135 / 0.155: only `thread_goal_updated`,
/// camelCase, active and paused.
#[test]
fn older_records_without_the_harness_message() {
    let recs = vec![meta("0.135.0"), updated(goal("active", 0, 0)), updated(goal("paused", 66477, 443))];
    let f = read(&recs);
    let g = the_goal(&f).expect("goal");
    assert_eq!(g.status, GoalStatus::Paused);
    assert_eq!(g.tokens_used, Some(66477));
    assert_eq!(g.time_used_s, Some(443));
    assert!(commands(&f).is_empty());
}

/// Outside code mode the tool is called directly (inferred: the same
/// result as a plain function output).
#[test]
fn direct_update_goal_call() {
    let mut recs = set();
    recs.push(r("event_msg", json!({"type":"task_started","turn_id":"t1"})));
    recs.push(r("response_item", json!({"type":"function_call","name":"update_goal","arguments":"{\"status\":\"complete\"}","call_id":"call_9"})));
    recs.push(r("response_item", json!({"type":"function_call_output","call_id":"call_9","output":json!({"goal":goal("complete", 900, 5)}).to_string()})));
    let f = read(&recs);
    assert_eq!(the_goal(&f).expect("goal").status, GoalStatus::Met);
}

/// Text that only looks like a goal result, from a command's output, is not one.
#[test]
fn shell_output_mentioning_a_goal_is_not_one() {
    let mut recs = set();
    recs.push(r("event_msg", json!({"type":"task_started","turn_id":"t1"})));
    recs.push(r("response_item", json!({"type":"function_call","name":"shell","arguments":"{\"command\":[\"cat\",\"g.json\"]}","call_id":"call_8"})));
    recs.push(r("response_item", json!({"type":"function_call_output","call_id":"call_8","output":json!({"goal":goal("complete", 1, 1)}).to_string()})));
    let f = read(&recs);
    assert_eq!(the_goal(&f).expect("goal").status, GoalStatus::Active);
}
