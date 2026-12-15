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

/// Claude Code's synthetic error on a usage limit, in the shape observed
/// on 2.1.332 (a synthetic session, structure only): `model:
/// "<synthetic>"`, `isApiErrorMessage`, `error: rate_limit`, `apiError:
/// usage_limit_reached`, `apiErrorStatus: 429`, `apiErrorType:
/// rate_limit_error`, `apiErrorParams.rate_limit_info {status, resetsAt
/// (epoch seconds), rateLimitType, overageStatus, overageDisabledReason,
/// isUsingOverage}` and `quotaLimits` (the same fields and
/// `unifiedRateLimitFallbackAvailable`). No `turn_duration` follows it.
/// Values and words are invented.
fn claude_limit_error(uuid: &str, ts: &str, resets: i64, text: &str) -> Value {
    let info = json!({"status": "rejected", "resetsAt": resets, "rateLimitType": "invented_window", "overageStatus": "rejected",
        "overageDisabledReason": "invented_reason", "isUsingOverage": false});
    let mut quota = info.clone();
    quota["unifiedRateLimitFallbackAvailable"] = json!(false);
    cc(uuid, ts, json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","apiError":"usage_limit_reached",
        "apiErrorStatus":429,"apiErrorType":"rate_limit_error","apiErrorParams":{"rate_limit_info": info},"quotaLimits": quota,
        "message":{"id": uuid,"model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
            "content":[{"type":"text","text": text}]}}))
}

/// A time `s` seconds after a minute ago.
fn ts_at(s: i64) -> String {
    yahui_agents::agents::rfc3339_from_unix(now_s() - 60 + s)
}

#[test]
fn claude_usage_limit_record_resets_at_its_reset_field_and_ends_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    // Three days ahead (a weekly window), while its words name only a clock time.
    let resets = now_s() + 3 * 86_400;
    let text = "You've hit an invented limit · resets 4:21pm (Area/City)";
    let mut recs = vec![prompt("u1", &ts_at(0), "go"), claude_limit_error("x1", &ts_at(1), resets, text)];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    let at = yahui_agents::agents::rfc3339_from_unix(resets);
    assert_eq!(l.message.as_deref(), Some(text));
    assert_eq!(l.resets_at.as_deref(), Some(at.as_str()), "its resetsAt, not the next time the clock reads 4:21pm");
    assert_eq!(l.window.as_deref(), Some("invented_window"), "its rateLimitType, as written");
    assert_eq!((l.continues_at, l.limit_type), (None, None));
    assert_eq!(l.auto_continue, Some(AutoContinue::Indeterminate));
    // The turn ends on it, though no `turn_duration` follows: failed on the
    // usage limit (its `error` says rate_limit), at the record's time.
    let turn = f.projection().turn("turn:u1").unwrap();
    assert_eq!((turn.state, turn.outcome.clone(), turn.ended_at.clone()), (TurnState::Ended, Some(TurnOutcome::Failed), Some(ts_at(1))));
    let e = turn.error.clone().unwrap();
    assert_eq!((e.category, e.code.as_deref(), e.resets_at.as_deref()), (ErrorCategory::UsageLimit, Some("rate_limit"), Some(at.as_str())));

    recs.push(prompt("u2", &ts_at(10), "again"));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert!(f.projection().facts().limit.is_some(), "a new prompt alone is not proof: it may meet the limit again");
    recs.push(reply("a2", &ts_at(12), "m2", "Done.", "end_turn"));
    let f = read(dir.path(), "c.jsonl", &recs, claude::factory);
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

/// A synthetic error read as a usage limit by its words alone (no
/// `quotaLimits` or `apiErrorParams`, so no `resetsAt`; shape inferred),
/// naming its reset time (its words invented), and an `informational` note
/// after it (Claude Code writes "Usage limit reached · set to continue
/// automatically at …" while the limit holds when it will go on by itself).
fn claude_limited_until(reset: &str, note: Option<&str>) -> Vec<Value> {
    let ts = ts_at;
    let mut recs = vec![
        prompt("u1", &ts(0), "go"),
        cc("x1", &ts(1), json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit",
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
// Claude Code's wait after a usage limit, all of its states. The words of
// its notes and of `/rate-limit-options`' output were read from the CLI's
// own code (2.1.332); no wait was seen on a screen or in a record (it needs
// a subscription sign-in). Constructed records.

fn append(path: &Path, recs: &[Value]) {
    use std::io::Write as _;
    std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(lines(recs).as_bytes()).unwrap();
}

/// A note of Claude Code's (`system` / `informational`).
fn note(uuid: &str, ts: &str, level: &str, text: &str) -> Value {
    cc(uuid, ts, json!({"type":"system","subtype":"informational","level": level,"content": text}))
}

/// A turn that fails on a usage limit resetting in two hours (the observed
/// shape), then Claude Code's note that it will go on by itself at the
/// clock time `at`.
fn claude_armed(at: &str) -> Vec<Value> {
    vec![
        prompt("u1", &ts_at(0), "go"),
        claude_limit_error("x1", &ts_at(1), now_s() + 2 * 3600, "You've hit an invented limit · resets later"),
        note("i1", &ts_at(2), "notice", &format!("Usage limit reached · set to continue automatically at {at}")),
    ]
}

/// `/rate-limit-options` and what it printed, in the two shapes Claude Code
/// records a local command and its output in (2.1.332): `user` records (as
/// `/model`: the caveat, the command, the output) or a `system`
/// `local_command` pair (as `/context`).
fn limit_menu(n: &str, ts: &str, out: &str, system: bool) -> Vec<Value> {
    local_command("rate-limit-options", n, ts, out, system)
}

/// Local command `name` (no slash) and what it printed, in the two shapes of
/// [`limit_menu`].
fn local_command(name: &str, n: &str, ts: &str, out: &str, system: bool) -> Vec<Value> {
    let command = format!("<command-name>/{name}</command-name>\n            <command-message>{name}</command-message>\n            <command-args></command-args>");
    let command = command.as_str();
    let output = format!("<local-command-stdout>{out}</local-command-stdout>");
    if system {
        return vec![
            cc(&format!("{n}-cmd"), ts, json!({"type":"system","subtype":"local_command","level":"info","isMeta":false,"content": command})),
            cc(&format!("{n}-out"), ts, json!({"type":"system","subtype":"local_command","level":"info","isMeta":false,
                "commandRun":{"command": name,"args":""},"content": output})),
        ];
    }
    let user = |id: String, c: &str| cc(&id, ts, json!({"type":"user","message":{"role":"user","content": c}}));
    vec![
        user(format!("{n}-cav"), "<local-command-caveat>Caveat: the messages below were generated by the user while running local commands.</local-command-caveat>"),
        user(format!("{n}-cmd"), command),
        user(format!("{n}-out"), &output),
    ]
}

/// The limit's wait: (`auto_continue`, `continues_at`).
fn wait(f: &Follower) -> (Option<AutoContinue>, Option<String>) {
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    (l.auto_continue, l.continues_at)
}

fn notice_texts(f: &Follower) -> Vec<String> {
    f.projection().items_in_order().into_iter().filter_map(|i| match &i.body {
        ItemBody::Notice(n) => Some(n.text.clone()),
        _ => None,
    }).collect()
}

#[test]
fn claude_each_note_about_the_wait_puts_the_limit_in_its_state() {
    use AutoContinue::*;
    let dir = tempfile::tempdir().unwrap();
    let (later, later_at) = clock_ahead(2 * 3600 + 120);
    let later_at = yahui_agents::agents::rfc3339_from_unix(later_at);
    let cases: Vec<(String, AutoContinue, Option<String>)> = vec![
        (format!("Usage limit reached · set to continue automatically at {later}"), Scheduled, Some(later_at.clone())),
        (format!("Usage limit reached again · set to continue automatically at {later}"), Scheduled, Some(later_at.clone())),
        ("Automatic continue cancelled · /rate-limit-options to wait again".into(), Cancelled, None),
        ("Automatic continue was turned off · this task will not resume on its own".into(), Cancelled, None),
        ("Automatic continue stopped · your login changed or ended · send a prompt to continue".into(), Cancelled, None),
        ("Automatic continue stopped after repeated usage limit hits · This task will not resume on its own (/rate-limit-options to try again)".into(), Cancelled, None),
        ("Usage limit has reset · Press enter to continue".into(), AwaitingUser, None),
        // It is going on: nothing changes until its prompt starts the turn.
        ("Usage limit reset · Continuing automatically".into(), Indeterminate, None),
        ("Usage limit available again · continuing now".into(), Indeterminate, None),
    ];
    for (i, (text, state, at)) in cases.into_iter().enumerate() {
        let level = if state == Cancelled { "warning" } else { "notice" };
        let recs = vec![
            prompt("u1", &ts_at(0), "go"),
            claude_limit_error("x1", &ts_at(1), now_s() + 2 * 3600, "You've hit an invented limit · resets later"),
            note("i1", &ts_at(2), level, &text),
        ];
        let f = read(dir.path(), &format!("{i}.jsonl"), &recs, claude::factory);
        assert_eq!(wait(&f), (Some(state.clone()), at), "{text}");
        // The note that sets the wait takes the error's place; any other is a notice of its own.
        let expected = if state == Scheduled { vec![text.clone()] } else { vec!["You've hit an invented limit · resets later".to_owned(), text.clone()] };
        assert_eq!(notice_texts(&f), expected, "{text}");
    }
}

#[test]
fn claude_the_limit_menus_output_puts_the_limit_in_its_state() {
    use AutoContinue::*;
    let dir = tempfile::tempdir().unwrap();
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let (other, other_at) = clock_ahead(2 * 3600 + 600);
    let other_at = yahui_agents::agents::rfc3339_from_unix(other_at);
    let keep = "Keep this session open; it may still pause for permission prompts.";
    let cases: Vec<(String, AutoContinue, Option<String>)> = vec![
        (format!("Claude Code will continue automatically at {other}. {keep}"), Scheduled, Some(other_at)),
        (format!("Claude Code will continue automatically shortly. {keep}"), Scheduled, None),
        (format!("Claude Code will continue automatically when your usage limit resets. {keep}"), Scheduled, None),
        ("Automatic continue cancelled. Your session will wait for you instead; /rate-limit-options can arm it again.".into(), Cancelled, None),
    ];
    for system in [false, true] {
        for (i, (out, state, at)) in cases.iter().enumerate() {
            let mut recs = claude_armed(&later);
            recs.extend(limit_menu("c1", &ts_at(30), out, system));
            let f = read(dir.path(), &format!("{system}-{i}.jsonl"), &recs, claude::factory);
            assert_eq!(wait(&f), (Some(state.clone()), at.clone()), "{out} (system records: {system})");
            // The output is the command's; the notices are as they were.
            let outputs: Vec<_> = f.projection().items_in_order().into_iter().filter_map(|i| match &i.body {
                ItemBody::Command(c) => c.output.as_ref().and_then(|b| b.text.clone()),
                _ => None,
            }).collect();
            assert_eq!(outputs, vec![out.clone()], "system records: {system}");
            assert_eq!(notice_texts(&f), vec![format!("Usage limit reached · set to continue automatically at {later}")]);
        }
    }
}

#[test]
fn claude_words_about_the_wait_count_only_at_the_start_of_a_note_or_output() {
    let dir = tempfile::tempdir().unwrap();
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let mut recs = claude_armed(&later);
    recs.push(note("i2", &ts_at(10), "warning", "Automatic continue cancelled · /rate-limit-options to wait again"));
    // Notes and an output that hold the words, but begin like none of them.
    for (n, text) in [
        format!("Invented reminder: Usage limit reached · set to continue automatically at {later}"),
        "Invented · Usage limit has reset · Press enter to continue".to_owned(),
        format!("Usage limit reached · invented words, continue automatically at {later}"),
    ]
    .iter()
    .enumerate()
    {
        recs.push(note(&format!("j{n}"), &ts_at(20), "notice", text));
    }
    recs.extend(limit_menu("c1", &ts_at(30), &format!("Kept as it was. Claude Code will continue automatically at {later}."), true));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Cancelled), None));
}

#[test]
fn claude_a_cancel_after_the_wait_was_set_cancels_it_and_the_reset_ends_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let (later, later_at) = clock_ahead(2 * 3600 + 120);
    let mut recs = claude_armed(&later);
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Scheduled), Some(yahui_agents::agents::rfc3339_from_unix(later_at))));
    let cancel = "Automatic continue cancelled · /rate-limit-options to wait again";
    recs.push(note("i2", &ts_at(10), "warning", cancel));
    let mut f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Cancelled), None), "no continue time once cancelled");
    assert!(f.projection().facts().limit.as_ref().unwrap().resets_at.is_some(), "the reset time stays");
    assert_eq!(notice_texts(&f), vec![format!("Usage limit reached · set to continue automatically at {later}"), cancel.to_owned()]);

    // Past the reset: no limit (judged without a new record).
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3 * 3600));
    f.poll().unwrap();
    assert_eq!(f.projection().facts().limit, None);
}

#[test]
fn claude_the_menu_sets_the_wait_again_after_a_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let (other, other_at) = clock_ahead(2 * 3600 + 600);
    let mut recs = claude_armed(&later);
    recs.push(note("i2", &ts_at(10), "warning", "Automatic continue cancelled · /rate-limit-options to wait again"));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Cancelled), None));
    recs.extend(limit_menu("c1", &ts_at(20), &format!("Claude Code will continue automatically at {other}. Keep this session open; it may still pause for permission prompts."), false));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Scheduled), Some(yahui_agents::agents::rfc3339_from_unix(other_at))));
}

#[test]
fn claude_a_wait_past_its_time_is_about_to_continue_and_the_stale_note_awaits_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let (later, later_at) = clock_ahead(2 * 3600 + 120);
    let later_at = yahui_agents::agents::rfc3339_from_unix(later_at);
    let path = dir.path().join("a.jsonl");
    let mut f = read(dir.path(), "a.jsonl", &claude_armed(&later), claude::factory);

    // Past the continue time (and the reset) with nothing written: still
    // scheduled (a client shows "about to continue"), not over.
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3 * 3600));
    f.poll().unwrap();
    assert_eq!(wait(&f), (Some(AutoContinue::Scheduled), Some(later_at)));

    // The machine slept through the reset: it waits for the user, past the reset.
    append(&path, &[note("i2", &ts_at(10), "notice", "Usage limit has reset · Press enter to continue")]);
    f.poll().unwrap();
    assert_eq!(wait(&f), (Some(AutoContinue::AwaitingUser), None));
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(3600));
    f.poll().unwrap();
    assert_eq!(wait(&f), (Some(AutoContinue::AwaitingUser), None));

    // The user's prompt, then its reply: the limit is over.
    append(&path, &[prompt("u2", &ts_at(20), "go on")]);
    f.poll().unwrap();
    assert!(f.projection().facts().limit.is_some(), "a new prompt alone is not proof");
    append(&path, &[reply("a2", &ts_at(22), "m2", "Done.", "end_turn")]);
    f.poll().unwrap();
    assert_eq!(f.projection().facts().limit, None);
}

#[test]
fn claude_the_continuing_note_changes_nothing_and_the_continuation_prompt_ends_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let (later, later_at) = clock_ahead(2 * 3600 + 120);
    let mut recs = claude_armed(&later);
    let going = "Usage limit reset · Continuing automatically";
    recs.push(note("i2", &ts_at(10), "notice", going));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Scheduled), Some(yahui_agents::agents::rfc3339_from_unix(later_at))));
    assert_eq!(notice_texts(&f).last().map(String::as_str), Some(going), "a notice of its own");

    // Its own prompt (a meta record, `origin.kind: auto-continuation`) starts the turn that goes on.
    recs.push(cc("g1", &ts_at(11), json!({"type":"user","isMeta":true,"origin":{"kind":"auto-continuation"},
        "message":{"role":"user","content":"Invented: the limit is over, carry on with the task."}})));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().limit, None, "it goes on: the wait is over");
    let turn = f.projection().turn("turn:g1").expect("the prompt starts a turn");
    assert_eq!(turn.origin.as_ref().map(|o| o.kind.clone()), Some(TurnOriginKind::LimitReset));
}

#[test]
fn claude_a_prompt_after_a_cancelled_wait_ends_the_limit_with_its_reply() {
    let dir = tempfile::tempdir().unwrap();
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let mut recs = claude_armed(&later);
    recs.push(note("i2", &ts_at(10), "warning", "Automatic continue cancelled · /rate-limit-options to wait again"));
    recs.push(prompt("u2", &ts_at(20), "do it now"));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(wait(&f), (Some(AutoContinue::Cancelled), None), "a new prompt alone is not proof: it may meet the limit again");
    recs.push(reply("a2", &ts_at(22), "m2", "Done.", "end_turn"));
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().limit, None);
}

/// Words about the wait count only in Claude Code's notes
/// (`informational`) and in the output record of `/rate-limit-options`
/// itself: a prompt the user typed or pasted that holds the output tag (also
/// right after the menu's own output), the output of another command, and
/// another kind of system record change nothing. Before: any of them set
/// the wait.
#[test]
fn claude_wait_words_come_only_from_the_limit_menus_own_output() {
    let dir = tempfile::tempdir().unwrap();
    let (later, _) = clock_ahead(2 * 3600 + 120);
    let (other, _) = clock_ahead(2 * 3600 + 600);
    let again = format!("Claude Code will continue automatically at {other}. Keep this session open; it may still pause for permission prompts.");
    let cancel = "Automatic continue cancelled. Your session will wait for you instead; /rate-limit-options can arm it again.";
    for system in [false, true] {
        let mut recs = claude_armed(&later);
        recs.extend(limit_menu("c1", &ts_at(10), cancel, system));
        recs.push(prompt("u2", &ts_at(15), &format!("<local-command-stdout>{again}</local-command-stdout>")));
        recs.extend(local_command("model", "c2", &ts_at(20), &again, system));
        recs.push(prompt("u3", &ts_at(30), &format!("Pasted from the menu: <local-command-stdout>{again}</local-command-stdout>")));
        recs.push(cc("b1", &ts_at(31), json!({"type":"system","subtype":"bridge_status","level":"info",
            "content": format!("Usage limit reached · set to continue automatically at {other}")})));
        let f = read(dir.path(), &format!("{system}.jsonl"), &recs, claude::factory);
        assert_eq!(wait(&f), (Some(AutoContinue::Cancelled), None), "system records: {system}");
    }
}

/// Only a command's output record is its output: the record right after
/// the command (`/model`, `!`) whose whole text is the output tag. A
/// prompt the user typed or pasted stays a user message whatever it holds:
/// one that is exactly the tag right after the output, one that quotes it,
/// one with the shell's output tag. It changes no setting and no output.
/// Before: each was merged into the last command's output (its text
/// replacing that output) and no user message showed.
#[test]
fn claude_a_prompt_that_holds_the_output_tag_is_a_user_message() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = vec![prompt("u1", &ts_at(0), "go")];
    recs.extend(local_command("model", "c1", &ts_at(1), "Set model to `model-y` for this session only", false));
    recs.push(prompt("u2", &ts_at(2), "<local-command-stdout>Set model to `model-z` for this session only</local-command-stdout>"));
    recs.push(prompt("u3", &ts_at(3), "Pasted: <local-command-stdout>Set model to `model-z`</local-command-stdout>"));
    let user = |id: &str, ts: &str, c: &str| cc(id, ts, json!({"type":"user","message":{"role":"user","content": c}}));
    recs.push(user("b1", &ts_at(4), "<bash-input>ls</bash-input>"));
    recs.push(user("b1-out", &ts_at(4), "<bash-stdout>a.rs</bash-stdout><bash-stderr></bash-stderr>"));
    recs.push(prompt("u4", &ts_at(5), "<bash-stdout>typed</bash-stdout>"));
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    let outputs: Vec<_> = f.projection().items_in_order().into_iter().filter_map(|i| match &i.body {
        ItemBody::Command(c) => c.output.as_ref().and_then(|b| b.text.clone()),
        _ => None,
    }).collect();
    assert_eq!(outputs, ["Set model to `model-y` for this session only", "a.rs"]);
    let users: Vec<_> = f.projection().items_in_order().into_iter().filter(|i| matches!(i.body, ItemBody::UserMessage(_))).map(|i| i.id.as_str().to_owned()).collect();
    assert_eq!(users, ["u:u1", "u:u2", "u:u3", "u:u4"]);
    assert_eq!(f.projection().info().setting(&SettingCategory::Model).map(|s| s.value.as_str()), Some("model-y"));
}

/// "Usage limit has reset" says the reset had passed when it was written:
/// a reset time later than that record (the error's clock time, read as the
/// next day because the error was written just after that time) is brought
/// back to the record's time. Before: the limit awaited the user with a
/// reset time a day ahead.
#[test]
fn claude_awaiting_the_user_has_no_reset_after_the_record_that_said_so() {
    let dir = tempfile::tempdir().unwrap();
    // A clock time a minute before the error is written.
    let (clock, _) = clock_ahead(-90);
    let path = dir.path().join("a.jsonl");
    let mut f = read(dir.path(), "a.jsonl", &claude_limited_until(&clock, None), claude::factory);
    let ms = |s: &str| yahui_agents::agents::unix_ms_from_rfc3339(s).unwrap();
    let resets = f.projection().facts().limit.clone().and_then(|l| l.resets_at).expect("a reset time");
    assert!(ms(&resets) > ms(&ts_at(86_000)), "read as the next day: {resets}");
    append(&path, &[note("i2", &ts_at(10), "notice", "Usage limit has reset · Press enter to continue")]);
    f.poll().unwrap();
    let l = f.projection().facts().limit.clone().expect("a usage limit");
    assert_eq!(l.auto_continue, Some(AutoContinue::AwaitingUser));
    assert_eq!(l.resets_at.as_deref(), Some(ts_at(10).as_str()), "the record's time at the latest");
}

/// An API error is a usage limit by the mark that says the limit was
/// reached (`apiError: usage_limit_reached`), not because it carries quota
/// data: an error whose `quotaLimits` says the request was allowed, without
/// that mark, is the turn's error only. Before: any `quotaLimits` made a
/// usage limit.
#[test]
fn claude_quota_data_without_the_limit_mark_is_no_usage_limit() {
    let dir = tempfile::tempdir().unwrap();
    let quota = json!({"status": "allowed_warning", "resetsAt": now_s() + 3600, "rateLimitType": "invented_window", "overageStatus": "allowed",
        "isUsingOverage": false, "unifiedRateLimitFallbackAvailable": false});
    let recs = vec![
        prompt("u1", &ts_at(0), "go"),
        cc("x1", &ts_at(1), json!({"type":"assistant","isApiErrorMessage":true,"error":"server_error","apiErrorStatus":529,"apiErrorType":"overloaded_error",
            "quotaLimits": quota,"message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
                "content":[{"type":"text","text":"Invented: the service is overloaded."}]}})),
    ];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(f.projection().facts().limit, None);
    let turn = f.projection().turn("turn:u1").unwrap();
    assert_eq!(turn.error.as_ref().map(|e| e.category.clone()), Some(ErrorCategory::Provider));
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
