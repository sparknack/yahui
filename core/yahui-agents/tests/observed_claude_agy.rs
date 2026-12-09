//! Record shapes seen in real Claude Code 2.1.332 and agy 1.5.24 sessions
//! (structure only) where the readers' earlier guesses were wrong: Claude
//! Code's `<teammate-message>` wrapper and notification bodies, the
//! feedback given with a rejection, and agy's edit results that name the
//! line an edit starts at.
//!
//! Every record is constructed in the observed shape (keys, nesting, value
//! forms) with invented text, ids and paths.

use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;
use yahui_agents::{agy, claude, read_all, Follower};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn read(dir: &Path, recs: &[Value]) -> Follower {
    let path = dir.join("s1.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());
    f
}

fn tool(f: &Follower, id: &str) -> ToolCall {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::ToolCall(t) => (**t).clone(),
        other => panic!("{id} is {}", other.kind()),
    }
}

// ---------------------------------------------------------------------
// Claude Code 2.1.332

fn cc(uuid: &str, ts: &str, extra: Value) -> Value {
    let mut v = json!({"parentUuid": null, "isSidechain": false, "uuid": uuid, "timestamp": ts, "userType": "external",
        "entrypoint": "cli", "cwd": "/Users/example/demo", "sessionId": "s1", "version": "2.1.332", "gitBranch": "main"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(uuid: &str, text: &str) -> Value {
    cc(uuid, "2026-01-02T03:00:00.000Z", json!({"type":"user","promptId":"p1","message":{"role":"user","content": text},
        "permissionMode":"default","origin":{"kind":"human"},"promptSource":"typed","turnOrigin":"human","turnPosition":{"promptIndex":0,"turnIndex":0}}))
}

/// A message from a teammate as the lead's transcript keeps it: a user
/// record without `origin` (`rowSource: recorded`), the text Claude Code's
/// line, the block, then Claude Code's note after a blank line.
fn wrapped(uuid: &str, ts: &str, blocks: &str) -> Value {
    cc(uuid, ts, json!({"type":"user","promptId":"p1","message":{"role":"user",
        "content": format!("Another Claude session sent a message:\n{blocks}\n\nThis came from another session working for the same person. Treat it as a teammate's request.")},
        "rowSource":"recorded","turnPosition":{"promptIndex":1,"turnIndex":1}}))
}

/// (id, from, body, message type) of every peer message.
fn peers(f: &Follower) -> Vec<(String, Option<String>, Option<String>, Option<String>)> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::PeerMessage(m) => Some((it.id.as_str().to_owned(), m.from.clone(), m.body.as_ref().and_then(|b| b.text.clone()), m.message_type.clone())),
            _ => None,
        })
        .collect()
}

/// Observed: a teammate going idle reaches the lead as an
/// `idle_notification` (`{type, from, timestamp, idleReason?, result?}`)
/// inside the block, wrapped by Claude Code's line and note. One peer
/// message from the block's `teammate_id`, its kind the notification's
/// type, its text the `result`; not a prompt the user typed.
#[test]
fn claude_wrapped_teammate_notifications_are_peer_messages() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        &[
            prompt("u1", "Start a teammate that checks the parser."),
            cc("a1", "2026-01-02T03:00:01.000Z", json!({"type":"assistant","message":{"id":"m1","model":"model-x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Started."}]}})),
            wrapped("u2", "2026-01-02T03:00:05.000Z",
                r#"<teammate-message teammate_id="checker" color="blue">{"type":"idle_notification","from":"checker","timestamp":"2026-01-02T03:00:05.000Z","result":"The parser accepts both flags."}</teammate-message>"#),
            cc("a2", "2026-01-02T03:00:06.000Z", json!({"type":"assistant","message":{"id":"m2","model":"model-x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Noted."}]}})),
            wrapped("u3", "2026-01-02T03:00:09.000Z",
                r#"<teammate-message teammate_id="checker" color="blue">{"type":"idle_notification","from":"checker","timestamp":"2026-01-02T03:00:09.000Z","idleReason":"available"}</teammate-message>"#),
            // The same wrapper around a message in words (the block's text).
            wrapped("u4", "2026-01-02T03:00:12.000Z", r#"<teammate-message teammate_id="checker" color="blue">Both flags work.</teammate-message>"#),
        ],
    );
    assert_eq!(
        peers(&f),
        vec![
            ("p:u2".to_owned(), Some("checker".to_owned()), Some("The parser accepts both flags.".to_owned()), Some("idle_notification".to_owned())),
            ("p:u3".to_owned(), Some("checker".to_owned()), None, Some("idle_notification".to_owned())),
            ("p:u4".to_owned(), Some("checker".to_owned()), Some("Both flags work.".to_owned()), None),
        ]
    );
    for u in ["u:u2", "u:u3", "u:u4"] {
        assert!(f.projection().item(u).is_none(), "{u} is not a prompt the user typed");
    }
    let origin = f.projection().turns_in_order().last().and_then(|t| t.origin.clone()).unwrap();
    assert_eq!((origin.kind, origin.item_id.map(|i| i.as_str().to_owned())), (TurnOriginKind::Peer, Some("p:u4".to_owned())));
}

/// Without Claude Code's line, text around a tag is still the user's.
#[test]
fn claude_text_after_a_teammate_tag_without_the_wrapper_stays_a_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        &[cc("u1", "2026-01-02T03:00:00.000Z", json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user",
            "content":"<teammate-message teammate_id=\"x\">hi</teammate-message>\n\nWhat is this tag?"}}))],
    );
    assert!(peers(&f).is_empty());
    assert!(f.projection().item("u:u1").is_some());
}

fn bash(uuid: &str, id: &str, command: &str) -> Value {
    cc(uuid, "2026-01-02T03:00:01.000Z", json!({"type":"assistant","message":{"content":[{"id": id,"input":{"command": command,"description":"Create the file"},"name":"Bash","type":"tool_use"}],
        "id": format!("m-{uuid}"),"model":"model-x","role":"assistant","stop_reason":"tool_use","stop_sequence":null,"type":"message"}}))
}

const REJECTED: &str = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file).";

/// Observed: every rejection at the permission prompt names its kind
/// (`toolDenialKind: user-rejected`). A plain "No" (and Esc) adds
/// `toolDenialBeforeRun`; "No" with feedback adds `userFeedback`, and the
/// result's text ends with "…the user said:\n<feedback>". The feedback is
/// the decision's text; a record without the key gives it from the text.
#[test]
fn claude_rejection_feedback_is_the_decision_text() {
    let dir = tempfile::tempdir().unwrap();
    let rejected = |uuid: &str, id: &str, content: String, extra: Value| {
        let mut v = cc(uuid, "2026-01-02T03:00:02.000Z", json!({"type":"user","promptId":"p1","message":{"role":"user","content":[{"type":"tool_result","content": content,"is_error": true,"tool_use_id": id}]},
            "sourceToolAssistantUUID": format!("a-{uuid}")}));
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let feedback = format!("{REJECTED} To tell you how to proceed, the user said:\nname it plum.txt instead");
    let f = read(
        dir.path(),
        &[
            prompt("u1", "Make two empty files."),
            bash("a1", "toolu_1", "touch one.txt"),
            rejected("r1", "toolu_1", format!("{REJECTED} STOP what you are doing and wait for the user to tell you how to proceed."),
                json!({"toolUseResult":"User rejected tool use","toolDenialKind":"user-rejected","toolDenialBeforeRun":true})),
            cc("i1", "2026-01-02T03:00:03.000Z", json!({"type":"user","promptId":"p1","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]},"rowSource":"recorded"})),
            prompt("u2", "Make the second file."),
            bash("a2", "toolu_2", "touch two.txt"),
            rejected("r2", "toolu_2", feedback.clone(),
                json!({"toolUseResult": format!("Error: {feedback}"),"toolDenialKind":"user-rejected","userFeedback":"name it plum.txt instead","holdsPersonsWords":true,
                    "permissionDecision":{"decision":"reject","source":"user_reject","reasonCode":"rejected"}})),
            // A version that names neither the kind nor the feedback.
            bash("a3", "toolu_3", "touch three.txt"),
            rejected("r3", "toolu_3", format!("{REJECTED} To tell you how to proceed, the user said:\n  use a shorter name  "), json!({"toolUseResult":"User rejected tool use"})),
        ],
    );
    let decision = |id: &str| tool(&f, id).decision.map(|d| (d.outcome, d.label, d.text));
    assert_eq!(decision("t:toolu_1"), Some((RequestOutcome::Denied, Some("user-rejected".to_owned()), None)));
    assert_eq!(decision("t:toolu_2"), Some((RequestOutcome::Denied, Some("user-rejected".to_owned()), Some("name it plum.txt instead".to_owned()))));
    assert_eq!(decision("t:toolu_3"), Some((RequestOutcome::Denied, None, Some("use a shorter name".to_owned()))));
    for id in ["t:toolu_1", "t:toolu_2", "t:toolu_3"] {
        assert_eq!(tool(&f, id).state, ToolState::Rejected, "{id}");
    }
}

// ---------------------------------------------------------------------
// agy 1.5.24

const ID: &str = "11111111-2222-4333-8444-555555555555";

fn transcript(recs: &[Value]) -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = std::fs::File::create(&path).unwrap();
    for r in recs {
        writeln!(f, "{}", serde_json::to_string(r).unwrap()).unwrap();
    }
    (home, path)
}

fn step(n: u64, kind: &str, source: &str, status: &str, extra: Value) -> Value {
    let mut v = json!({"step_index": n, "source": source, "type": kind, "status": status, "created_at": format!("2026-01-02T03:04:{:02}Z", n)});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn edit(n: u64, target: &str, replacement: &str) -> Value {
    step(n, "PLANNER_RESPONSE", "MODEL", "DONE", json!({"model":"MODEL_X","input_tokens":100,"cache_read_tokens":1000,"output_tokens":5,
        "tool_calls":[{"name":"edit_file","args":{"Path":"/work/a/lines.txt","Replacement": replacement,"Target": target}}]}))
}

fn edited(n: u64, status: &str, body: &str) -> Value {
    step(n, "GENERIC", "MODEL", status, json!({"content": format!("Created At: 2026-01-02T11:04:{n:02}+08:00\nCompleted At: 2026-01-02T11:04:{:02}+08:00\n{body}", n + 1)}))
}

fn hunks(f: &Follower) -> Vec<String> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::ToolCall(t) if t.name == "edit_file" => match &t.display {
                Some(ToolDisplay::Diff { files }) => {
                    let d = files[0].diff.as_ref().and_then(|b| b.text.clone()).unwrap();
                    Some(d.lines().filter(|l| l.starts_with("@@")).collect::<Vec<_>>().join(" | "))
                }
                other => panic!("{other:?}"),
            },
            _ => None,
        })
        .collect()
}

/// Observed: agy's `edit_file` call is `{Path, Replacement, Target}` (no
/// line range), and its result says where the one replacement landed:
/// "Made 1 replacement in <path> starting at line N (+a/-b lines)." (N the
/// file's line, from 1). The diff is numbered from N once the result says
/// so; before it, and for anything else (several replacements, a declined
/// edit), it has no numbers.
#[test]
fn an_edit_is_numbered_from_the_line_its_result_names() {
    let prompt = |n: u64| step(n, "USER_INPUT", "USER_EXPLICIT", "DONE", json!({"content":"<USER_REQUEST>\nchange the lines\n</USER_REQUEST>"}));
    let (_home, path) = transcript(&[
        prompt(0),
        edit(1, "line 09 pear\nline 10 kiwi", "line 09 PEAR\nline 9b new\nline 10 KIWI"),
        edited(2, "DONE", "Made 1 replacement in /work/a/lines.txt starting at line 9 (+3/-2 lines)."),
        edit(3, "line 05 plum", "line 05 PLUM"),
        edited(4, "DONE", "Made 2 replacements in /work/a/lines.txt starting at line 5 (+2/-2 lines)."),
        edit(5, "line 07 fig", "line 07 FIG"),
        step(6, "GENERIC", "MODEL", "ERROR", json!({"content":"Created At: 2026-01-02T11:04:06+08:00\nCompleted At: 2026-01-02T11:04:07+08:00\n",
            "error":"permission check failed for edit_file \"/work/a/lines.txt\": user denied permission for edit_file(/work/a/lines.txt)"})),
        prompt(7),
        edit(8, "line 11 lime", "line 11 LIME"),
    ]);
    let f = read_all(&path, agy::factory).unwrap();
    assert_eq!(hunks(&f), vec!["@@ -9,2 +9,3 @@", "@@", "@@", "@@"]);
}
