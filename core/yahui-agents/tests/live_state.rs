//! Live facts the readers produce from their records: Claude Code's retry
//! countdown, usage limits (Codex, Claude Code) and Claude Code's schedules.
//! Every fixture is CONSTRUCTED from the documented shapes with invented
//! text and times; none is copied from a real session.

use serde_json::{json, Value};
use std::path::Path;
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn read(dir: &Path, name: &str, recs: &[Value], factory: yahui_agents::follower::FormatFactory) -> Follower {
    let path = dir.join(name);
    std::fs::write(&path, lines(recs)).unwrap();
    read_all(&path, factory).unwrap()
}

// ---------------------------------------------------------------------
// Claude Code

fn cc(uuid: &str, ts: &str, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
        "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(uuid: &str, ts: &str, text: &str) -> Value {
    cc(uuid, ts, json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content": text}}))
}

fn reply(uuid: &str, ts: &str, id: &str, text: &str, stop: &str) -> Value {
    cc(uuid, ts, json!({"type":"assistant","message":{"id": id,"model":"model-x","role":"assistant","stop_reason": stop,
        "content":[{"type":"text","text": text}]}}))
}

/// The stored retry record (`api_error` with `retryInMs`, `retryAttempt`,
/// `maxRetries`).
fn api_error(uuid: &str, ts: &str, attempt: u64, in_ms: u64) -> Value {
    cc(uuid, ts, json!({"type":"system","subtype":"api_error","level":"error",
        "error":{"status":529,"error":{"type":"overloaded_error","message":"Overloaded"}},
        "retryInMs": in_ms, "retryAttempt": attempt, "maxRetries": 10}))
}

#[test]
fn claude_retry_has_its_next_attempt_time_and_clears_when_the_turn_continues() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = vec![
        prompt("u1", "2026-01-01T10:00:00.000Z", "go"),
        api_error("e1", "2026-01-01T10:00:01.000Z", 1, 1500),
        api_error("e2", "2026-01-01T10:00:03.000Z", 2, 4000),
    ];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    let r = f.projection().facts().retry.clone().expect("retrying");
    assert_eq!((r.attempt, r.max_attempts), (Some(2), Some(10)));
    assert_eq!(r.next_at.as_deref(), Some("2026-01-01T10:00:07Z"), "the record's time plus retryInMs");
    assert_eq!(r.reason.as_deref(), Some("Overloaded"));

    recs.push(reply("a1", "2026-01-01T10:00:08.000Z", "m1", "Done.", "end_turn"));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().retry, None, "the reply came: no longer retrying");
}

// ---------------------------------------------------------------------
// Usage limits

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn cx(ts: &str, t: &str, p: Value) -> Value {
    json!({"timestamp": ts, "type": t, "payload": p})
}

/// A Codex rollout whose turn fails on the usage limit, after a
/// `token_count` whose primary window is used up (`rate_limits {primary,
/// secondary {used_percent, window_minutes, resets_at},
/// rate_limit_reached_type}`; the error's `codex_error_info`
/// `usage_limit_exceeded`).
fn codex_limited(primary_reset: i64) -> Vec<Value> {
    let ts = "2026-01-01T10:00:00.000Z";
    vec![
        cx(ts, "session_meta", json!({"id":"0199a0a0-0000-7000-8000-000000000002","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        cx(ts, "turn_context", json!({"turn_id":"t1","cwd":"/w","model":"gpt-x","effort":"medium"})),
        cx(ts, "event_msg", json!({"type":"task_started","turn_id":"t1"})),
        cx(ts, "event_msg", json!({"type":"user_message","message":"go on"})),
        cx(ts, "event_msg", json!({"type":"token_count","info":null,"rate_limits":{"limit_id":"codex","rate_limit_reached_type":"invented_kind",
            "primary":{"used_percent":100.0,"window_minutes":300,"resets_at":primary_reset},
            "secondary":{"used_percent":41.0,"window_minutes":10080,"resets_at":primary_reset + 86_400}}})),
        cx(ts, "event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":null,
            "error":{"message":"You have reached your usage limit (invented text).","codex_error_info":"usage_limit_exceeded"}})),
    ]
}

#[test]
fn codex_usage_limit_builds_the_limit_and_clears_when_the_window_resets() {
    let dir = tempfile::tempdir().unwrap();
    let reset = now_s() + 3600;
    let mut f = read(dir.path(), "r.jsonl", &codex_limited(reset), yahui_agents::codex::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!(l.window.as_deref(), Some("300m"), "the window that is used up, named as in info.rate_limits");
    assert_eq!(l.resets_at.as_deref(), Some(yahui_agents::agents::rfc3339_from_unix(reset).as_str()));
    assert_eq!(l.message.as_deref(), Some("You have reached your usage limit (invented text)."));
    assert_eq!(l.limit_type.as_deref(), Some("invented_kind"));
    assert_eq!(l.continues_at, None, "Codex does not continue by itself");
    let turn = f.projection().turn("turn:t1").unwrap();
    assert_eq!(turn.error.as_ref().unwrap().resets_at, l.resets_at, "the failed turn says when, too");

    // An hour later the window has reset: no limit (judged without a new record).
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3700));
    f.poll().unwrap();
    assert_eq!(f.projection().facts().limit, None);
}

#[test]
fn codex_usage_limit_clears_when_the_next_turn_gets_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = codex_limited(now_s() + 3600);
    let ts = "2026-01-01T11:00:00.000Z";
    recs.push(cx(ts, "event_msg", json!({"type":"task_started","turn_id":"t2"})));
    recs.push(cx(ts, "event_msg", json!({"type":"user_message","message":"again"})));
    let f = read(dir.path(), "a.jsonl", &recs, yahui_agents::codex::factory);
    assert!(f.projection().facts().limit.is_some(), "a new turn alone is not proof: it may fail on the limit again");
    recs.push(cx(ts, "event_msg", json!({"type":"agent_message","message":"Done.","phase":"final_answer"})));
    let f = read(dir.path(), "b.jsonl", &recs, yahui_agents::codex::factory);
    assert_eq!(f.projection().facts().limit, None);
}

/// Claude Code's synthetic error message on a usage limit
/// (`model:"<synthetic>"`, `isApiErrorMessage`, `apiErrorType`,
/// `quotaLimits`, …). `quotaLimits`' own fields are not described, so
/// nothing is read from them; the text is invented.
fn claude_limited() -> Vec<Value> {
    vec![
        prompt("u1", "2026-01-01T10:00:00.000Z", "go"),
        cc("x1", "2026-01-01T10:00:01.000Z", json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","quotaLimits":{"invented":true},
            "message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
                "content":[{"type":"text","text":"Usage limit reached · invented reset words"}]}})),
    ]
}

#[test]
fn claude_usage_limit_message_is_the_limit_and_a_reply_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = claude_limited();
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!(l.message.as_deref(), Some("Usage limit reached · invented reset words"));
    assert_eq!((l.window, l.resets_at, l.continues_at, l.limit_type), (None, None, None, None), "nothing the notes do not describe");

    recs.push(prompt("u2", "2026-01-01T15:00:00.000Z", "again"));
    recs.push(reply("a2", "2026-01-01T15:00:02.000Z", "m2", "Done.", "end_turn"));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().limit, None);
}

/// A clock time `ahead_s` from now as this machine's clock reads it
/// ("4:30pm"), and that time (its minute) in epoch seconds.
fn clock_ahead(ahead_s: i64) -> (String, i64) {
    let at = (now_s() + ahead_s) / 60 * 60;
    let local = at + yahui_agents::agents::local_offset_secs(at);
    let (h, m) = (local.rem_euclid(86_400) / 3600, local.rem_euclid(3600) / 60);
    (format!("{}:{m:02}{}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "am" } else { "pm" }), at)
}

/// The usage-limit error naming its reset time (its words invented), and
/// an `informational` note after it (Claude Code writes "Usage limit
/// reached · set to continue automatically at …" while the limit holds when
/// it will go on by itself).
fn claude_limited_until(reset: &str, note: Option<&str>) -> Vec<Value> {
    let ts = |s: i64| yahui_agents::agents::rfc3339_from_unix(now_s() - 60 + s);
    let mut recs = vec![
        prompt("u1", &ts(0), "go"),
        cc("x1", &ts(1), json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","quotaLimits":{"invented":true},
            "message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
                "content":[{"type":"text","text": format!("Usage limit reached · invented words, back at {reset} (Area/City)")}]}})),
    ];
    if let Some(n) = note {
        recs.push(cc("i1", &ts(2), json!({"type":"system","subtype":"informational","level":"info","content": n})));
    }
    recs
}

#[test]
fn claude_usage_limit_says_when_it_resets_and_clears_then() {
    let dir = tempfile::tempdir().unwrap();
    let (clock, at) = clock_ahead(2 * 3600);
    let mut f = read(dir.path(), "a.jsonl", &claude_limited_until(&clock, None), claude::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    let at = yahui_agents::agents::rfc3339_from_unix(at);
    assert_eq!(l.resets_at.as_deref(), Some(at.as_str()), "the clock time its words name, the next time this machine's clock reads it");
    assert_eq!(l.continues_at, None, "not set to go on by itself");
    assert_eq!(l.auto_continue, Some(AutoContinue::Indeterminate), "Claude Code can go on by itself; nothing said whether it will");
    let turn = f.projection().turn("turn:u1").unwrap();
    assert_eq!(turn.error.as_ref().unwrap().resets_at, l.resets_at, "the failed turn says when, too");
    let notices: Vec<_> = f.projection().items_in_order().into_iter().filter(|i| matches!(i.body, ItemBody::Notice(_))).collect();
    assert_eq!(notices.len(), 1, "the error notice");

    // Past the reset: no limit (judged without a new record).
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3 * 3600));
    f.poll().unwrap();
    assert_eq!(f.projection().facts().limit, None);
}

#[test]
fn claude_usage_limit_that_goes_on_by_itself_is_one_notice_with_its_time() {
    let dir = tempfile::tempdir().unwrap();
    let (clock, at) = clock_ahead(2 * 3600);
    let (later, later_at) = clock_ahead(2 * 3600 + 120);
    let note = format!("Usage limit reached · set to continue automatically at {later}");
    let f = read(dir.path(), "a.jsonl", &claude_limited_until(&clock, Some(&note)), claude::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!(l.resets_at.as_deref(), Some(yahui_agents::agents::rfc3339_from_unix(at).as_str()));
    assert_eq!(l.continues_at.as_deref(), Some(yahui_agents::agents::rfc3339_from_unix(later_at).as_str()), "the time the note names");
    assert_eq!(l.auto_continue, Some(AutoContinue::Scheduled));
    // One notice for the one event: the note, in the error's place.
    let notices: Vec<_> = f.projection().items_in_order().into_iter().filter_map(|i| match &i.body {
        ItemBody::Notice(n) => Some((i.id.as_str().to_owned(), n.text.clone(), n.level.clone())),
        _ => None,
    }).collect();
    assert_eq!(notices, vec![("e:x1".to_owned(), note, Some(NoticeLevel::Info))]);
    assert_eq!(f.projection().turn("turn:u1").unwrap().outcome, Some(TurnOutcome::Failed), "the turn still failed on the limit");
}

#[test]
fn claude_notes_without_a_limit_or_a_time_stay_notices() {
    let dir = tempfile::tempdir().unwrap();
    let (clock, _) = clock_ahead(2 * 3600);
    // A note naming a time while no limit holds; a note without a time while one does.
    let mut recs = vec![cc("i0", &yahui_agents::agents::rfc3339_from_unix(now_s() - 120), json!({"type":"system","subtype":"informational","level":"warning","content": format!("Invented warning, resets {clock}")}))];
    recs.extend(claude_limited_until(&clock, Some("An invented note without a time")));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().items_in_order().into_iter().filter(|i| matches!(i.body, ItemBody::Notice(_))).count(), 3, "the warning, the error, the note");
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!(l.continues_at, None);
    assert_eq!(l.auto_continue, Some(AutoContinue::Indeterminate));
}

#[test]
fn claude_note_naming_a_time_during_a_limit_does_not_say_it_continues() {
    let dir = tempfile::tempdir().unwrap();
    let (clock, _) = clock_ahead(2 * 3600);
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let note = format!("Invented note about something else, at {later}");
    let f = read(dir.path(), "a.jsonl", &claude_limited_until(&clock, Some(&note)), claude::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!((l.continues_at, l.auto_continue), (None, Some(AutoContinue::Indeterminate)), "only Claude Code's own continue note schedules it");
    let notices: Vec<_> = f.projection().items_in_order().into_iter().filter_map(|i| match &i.body {
        ItemBody::Notice(n) => Some(n.text.clone()),
        _ => None,
    }).collect();
    assert_eq!(notices.len(), 2, "the error notice stays, and the note is its own notice: {notices:?}");
    assert_eq!(notices[1], note);
}

// ---------------------------------------------------------------------
// Claude Code schedules (`ScheduleWakeup` input
// `{delaySeconds?, reason?, prompt?, stop?, noop?}`, result `{scheduledFor,
// clampedDelaySeconds, wasClamped, stopped?, cancelledWakeups?}`;
// `CronCreate` `{cron, prompt, recurring?, durable?}` → `{id, humanSchedule,
// recurring, durable?, nextFireAt?}`; `CronDelete` `{id}` → `{id}`).

fn call(uuid: &str, ts: &str, id: &str, name: &str, input: Value) -> Value {
    cc(uuid, ts, json!({"type":"assistant","message":{"id": format!("m-{uuid}"),"model":"model-x","role":"assistant","stop_reason":"tool_use",
        "content":[{"type":"tool_use","id": id,"name": name,"input": input}]}}))
}

fn result(uuid: &str, ts: &str, id: &str, text: &str, tur: Value) -> Value {
    cc(uuid, ts, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text}]},"toolUseResult": tur}))
}

fn schedules(f: &Follower) -> Vec<(String, ScheduleKind, Option<String>, Option<String>, Option<bool>)> {
    f.projection().facts().schedules.iter().map(|s| (s.id.clone(), s.kind.clone(), s.label.clone(), s.next_at.clone(), s.recurring)).collect()
}

fn far(h: i64) -> String {
    yahui_agents::agents::rfc3339_from_unix(now_s() + h * 3600)
}

#[test]
fn claude_schedules_follow_wakeup_and_cron_calls() {
    let dir = tempfile::tempdir().unwrap();
    let t = "2026-01-01T10:00:00.000Z";
    let wake_at = far(1);
    let cron_at = far(5);
    let mut recs = vec![
        prompt("u1", t, "keep an eye on it"),
        call("a1", t, "toolu_w1", "ScheduleWakeup", json!({"delaySeconds": 3600, "reason": "check the build (invented)", "prompt": "check again"})),
        result("r1", t, "toolu_w1", "Wakeup scheduled", json!({"scheduledFor": wake_at, "clampedDelaySeconds": 3600, "wasClamped": false})),
        call("a2", t, "toolu_c1", "CronCreate", json!({"cron": "0 3 * * *", "prompt": "nightly review (invented)", "recurring": true})),
        result("r2", t, "toolu_c1", "Scheduled", json!({"id": "cron-1", "humanSchedule": "Every day at 03:00", "recurring": true, "nextFireAt": cron_at})),
    ];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(
        schedules(&f),
        vec![
            ("toolu_w1".into(), ScheduleKind::Wakeup, Some("check the build (invented)".into()), Some(wake_at.clone()), Some(false)),
            ("cron-1".into(), ScheduleKind::Cron, Some("Every day at 03:00".into()), Some(cron_at.clone()), Some(true)),
        ]
    );
    assert_eq!(f.projection().facts().schedules[1].expression.as_deref(), Some("0 3 * * *"));

    // A later wakeup replaces the pending one; CronDelete removes the cron.
    let wake2 = far(2);
    recs.push(call("a3", t, "toolu_w2", "ScheduleWakeup", json!({"delaySeconds": 7200, "prompt": "look again (invented)"})));
    recs.push(result("r3", t, "toolu_w2", "Wakeup scheduled", json!({"scheduledFor": wake2, "clampedDelaySeconds": 7200, "wasClamped": false, "cancelledWakeups": 1})));
    recs.push(call("a4", t, "toolu_d1", "CronDelete", json!({"id": "cron-1"})));
    recs.push(result("r4", t, "toolu_d1", "Deleted", json!({"id": "cron-1"})));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(schedules(&f), vec![("toolu_w2".into(), ScheduleKind::Wakeup, Some("look again (invented)".into()), Some(wake2), Some(false))]);

    // Stopping the loop removes the wakeup.
    recs.push(call("a5", t, "toolu_w3", "ScheduleWakeup", json!({"stop": true})));
    recs.push(result("r5", t, "toolu_w3", "Stopped", json!({"stopped": true})));
    let f = read(dir.path(), "c.jsonl", &recs, claude::factory);
    assert_eq!(schedules(&f), vec![]);
}

#[test]
fn claude_fired_wakeup_leaves_the_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let t = "2026-01-01T10:00:00.000Z";
    // A wakeup due in an hour; the record of its firing (`system`
    // `scheduled_task_fire`, fields not described) a second after.
    let at = now_s() + 3600;
    let recs = vec![
        prompt("u1", t, "later"),
        call("a1", t, "toolu_w1", "ScheduleWakeup", json!({"delaySeconds": 3600, "reason": "wake (invented)"})),
        result("r1", t, "toolu_w1", "ok", json!({"scheduledFor": yahui_agents::agents::rfc3339_from_unix(at), "clampedDelaySeconds": 3600, "wasClamped": false})),
        cc("f1", &yahui_agents::agents::rfc3339_from_unix(at + 1), json!({"type":"system","subtype":"scheduled_task_fire","level":"info","content":"invented"})),
    ];
    let mut f = read(dir.path(), "a.jsonl", &recs[..3], claude::factory);
    assert_eq!(schedules(&f).len(), 1, "pending");
    let fired = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(schedules(&fired), vec![], "fired");
    // Without a firing record, a wakeup well past its time is gone too (it
    // fires while the session runs, or never): judged on a poll.
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3600 + 11 * 60));
    f.poll().unwrap();
    assert_eq!(schedules(&f), vec![]);
}

#[test]
fn claude_other_api_errors_are_no_limit() {
    let dir = tempfile::tempdir().unwrap();
    let recs = vec![
        prompt("u1", "2026-01-01T10:00:00.000Z", "go"),
        cc("x1", "2026-01-01T10:00:01.000Z", json!({"type":"assistant","isApiErrorMessage":true,"error":"overloaded",
            "message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence","content":[{"type":"text","text":"Overloaded (invented)"}]}})),
    ];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().limit, None);
}

// ---------------------------------------------------------------------
// Sign-in (`live.auth`)

/// Claude Code's synthetic error message with an auth error code
/// (`error` `authentication_failed`, …); the text
/// is invented.
fn claude_auth_error(uuid: &str, code: &str) -> Value {
    cc(uuid, "2026-01-01T10:00:01.000Z", json!({"type":"assistant","isApiErrorMessage":true,"error": code,
        "message":{"id": uuid,"model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
            "content":[{"type":"text","text":"Invented sign-in words · please log in\nmore detail"}]}}))
}

#[test]
fn claude_auth_error_signs_out_and_a_reply_signs_in() {
    let dir = tempfile::tempdir().unwrap();
    for code in ["authentication_failed", "authentication_error", "oauth_org_not_allowed"] {
        let mut recs = vec![prompt("u1", "2026-01-01T10:00:00.000Z", "go"), claude_auth_error("x1", code)];
        let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
        let a = f.projection().facts().auth.clone().expect(code);
        assert_eq!(a.state, AuthStatus::SignedOut);
        assert_eq!(a.detail.as_deref(), Some("Invented sign-in words · please log in"), "the first line");
        assert_eq!((a.url, a.code), (None, None));

        recs.push(prompt("u2", "2026-01-01T10:05:00.000Z", "again"));
        let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
        assert!(f.projection().facts().auth.is_some(), "a new prompt alone is not proof");
        recs.push(reply("a2", "2026-01-01T10:05:02.000Z", "m2", "Done.", "end_turn"));
        let f = read(dir.path(), "c.jsonl", &recs, claude::factory);
        assert_eq!(f.projection().facts().auth, None, "{code}");
    }
}

#[test]
fn claude_login_command_clears_the_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    // As a user record (`<command-name>`), and as Claude Code 2.1.332's
    // `system` `local_command` pair.
    let echo = "<command-name>/login</command-name>\n<command-message>login</command-message>\n<command-args></command-args>";
    let echoes = [
        cc("c1", "2026-01-01T10:01:00.000Z", json!({"type":"user","message":{"role":"user","content": echo}})),
        cc("c1", "2026-01-01T10:01:00.000Z", json!({"type":"system","subtype":"local_command","level":"info","content": echo})),
    ];
    for e in echoes {
        let recs = vec![prompt("u1", "2026-01-01T10:00:00.000Z", "go"), claude_auth_error("x1", "authentication_failed"), e];
        let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
        assert_eq!(f.projection().facts().auth, None);
    }
    // Another command does not.
    let recs = vec![
        prompt("u1", "2026-01-01T10:00:00.000Z", "go"),
        claude_auth_error("x1", "authentication_failed"),
        cc("c1", "2026-01-01T10:01:00.000Z", json!({"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"}})),
    ];
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert!(f.projection().facts().auth.is_some());
}

#[test]
fn claude_other_api_errors_are_no_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let recs = vec![prompt("u1", "2026-01-01T10:00:00.000Z", "go"), claude_auth_error("x1", "overloaded")];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().auth, None);
}

/// A Codex turn that fails with `codex_error_info` `unauthorized`
/// (`CodexErrorInfo`; the message is invented).
fn codex_unauthorized() -> Vec<Value> {
    let ts = "2026-01-01T10:00:00.000Z";
    vec![
        cx(ts, "session_meta", json!({"id":"0199a0a0-0000-7000-8000-000000000003","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        cx(ts, "turn_context", json!({"turn_id":"t1","cwd":"/w","model":"gpt-x","effort":"medium"})),
        cx(ts, "event_msg", json!({"type":"task_started","turn_id":"t1"})),
        cx(ts, "event_msg", json!({"type":"user_message","message":"go on"})),
        cx(ts, "event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":null,
            "error":{"message":"Invented: your session has expired, sign in again.","codex_error_info":"unauthorized"}})),
    ]
}

#[test]
fn codex_unauthorized_signs_out_and_a_completed_turn_signs_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = codex_unauthorized();
    let f = read(dir.path(), "a.jsonl", &recs, yahui_agents::codex::factory);
    let a = f.projection().facts().auth.clone().expect("signed out");
    assert_eq!(a.state, AuthStatus::SignedOut);
    assert_eq!(a.detail.as_deref(), Some("Invented: your session has expired, sign in again."));
    assert_eq!(f.projection().turn("turn:t1").unwrap().error.as_ref().unwrap().category, ErrorCategory::Auth);

    let ts = "2026-01-01T11:00:00.000Z";
    recs.push(cx(ts, "event_msg", json!({"type":"task_started","turn_id":"t2"})));
    recs.push(cx(ts, "event_msg", json!({"type":"user_message","message":"again"})));
    let f = read(dir.path(), "b.jsonl", &recs, yahui_agents::codex::factory);
    assert!(f.projection().facts().auth.is_some(), "a new turn alone is not proof");
    recs.push(cx(ts, "event_msg", json!({"type":"agent_message","message":"Done.","phase":"final_answer"})));
    recs.push(cx(ts, "event_msg", json!({"type":"task_complete","turn_id":"t2","last_agent_message":"Done."})));
    let f = read(dir.path(), "c.jsonl", &recs, yahui_agents::codex::factory);
    assert_eq!(f.projection().facts().auth, None);
}

#[test]
fn codex_other_failures_are_no_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(dir.path(), "a.jsonl", &codex_limited(now_s() + 3600), yahui_agents::codex::factory);
    assert_eq!(f.projection().facts().auth, None);
}
