//! Agent session protocol: round trips, tolerance for unknown agent content,
//! the reducer and the outbox.

mod common;

use common::{exact, fixture};
use serde_json::{json, Value};
use yahui_protocol::agent::*;
use yahui_protocol::catalog::WatchEvent;
use yahui_protocol::command::{Command, CommandState, CommandSubmitParams};
use yahui_protocol::jsonrpc::{Request as RpcRequest, Response};
use yahui_protocol::{CommandId, ConversationId, MachineId, Revision, Seq, TerminalId, WatchId};

fn snapshot() -> ConversationSnapshot {
    exact(&fixture("agent/conversation_snapshot.json"))
}

fn small() -> ConversationState {
    let s: ConversationSnapshot = exact(&fixture("agent/small_snapshot.json"));
    ConversationState::from_snapshot(s).unwrap()
}

fn patches(name: &str) -> Vec<AgentPatch> {
    match fixture(&format!("agent/{name}.json")) {
        Value::Array(v) => v.iter().map(exact::<AgentPatch>).collect(),
        _ => panic!("{name} is not an array"),
    }
}

fn tool(state: &ConversationState, id: &str) -> ToolCall {
    match &state.item(id).unwrap().body {
        ItemBody::ToolCall(t) => (**t).clone(),
        other => panic!("{id} is {}", other.kind()),
    }
}

fn text_of(item: &Item) -> String {
    let blocks = item.body.blocks().unwrap();
    match &blocks[0] {
        Block::Text { body } => body.text.clone().unwrap(),
        _ => panic!("not text"),
    }
}

// --- Round trips -------------------------------------------------------------

#[test]
fn snapshot_round_trips_and_covers_every_family() {
    let s = snapshot();
    let kinds: std::collections::BTreeSet<&str> = s.items.iter().map(|i| i.kind()).collect();
    for k in [
        "user_message",
        "assistant_message",
        "reasoning",
        "tool_call",
        "compaction",
        "command",
        "hook",
        "config_change",
        "notice",
        "recap",
        "side_question",
        "peer_message",
        "task_notice",
        "request_record",
        "boundary",
        "gap",
        "unsupported",
    ] {
        assert!(kinds.contains(k), "missing item kind {k}");
    }
    let displays: std::collections::BTreeSet<String> = s
        .items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::ToolCall(t) => Some(
                t.display
                    .as_ref()
                    .map(|d| {
                        serde_json::to_value(d).unwrap()["type"]
                            .as_str()
                            .unwrap()
                            .to_owned()
                    })
                    .unwrap_or_else(|| "generic".into()),
            ),
            _ => None,
        })
        .collect();
    for d in [
        "shell", "diff", "read", "search", "web", "todo", "task", "question", "plan", "mcp",
        "generic",
    ] {
        assert!(displays.contains(d), "missing display {d}");
    }
    let live = s.live.as_ref().unwrap();
    assert_eq!(live.requests.len(), 2);
    assert_eq!(live.tasks.len(), 2);
    assert!(live.goal.is_some() && live.plan.is_some() && !live.queue.is_empty());
    assert_eq!(s.turns.len(), 4);
}

/// A session's rate-limit windows keep their period; the group they leave
/// out stays out on the wire.
#[test]
fn session_rate_limits_keep_their_period() {
    let s = snapshot();
    let w = &s.info.rate_limits;
    assert_eq!(
        w.iter()
            .map(|w| (w.window.as_str(), w.period_s))
            .collect::<Vec<_>>(),
        [("five_hour", Some(18_000)), ("seven_day", Some(604_800))]
    );
    assert!(w
        .iter()
        .all(|w| w.group.is_none() && w.group_name.is_none()));
    let wire = serde_json::to_value(&w[1]).unwrap();
    assert_eq!(
        wire,
        json!({"window": "seven_day", "period_s": 604_800, "used_percent": 31.5})
    );
}

/// A side question is in no turn; what the source does not have stays out
/// on the wire, and a state word this version does not know is kept.
#[test]
fn a_side_question_serializes_in_no_turn() {
    let s = snapshot();
    let it = s.items.iter().find(|i| i.kind() == "side_question").unwrap();
    assert!(it.turn_id.is_none());
    let ItemBody::SideQuestion(q) = &it.body else { panic!("not a side question") };
    assert_eq!(q.state, SideQuestionState::Completed);
    assert_eq!(q.question.as_ref().and_then(|b| b.text.as_deref()), Some("Which file holds the cache?"));
    assert_eq!(q.asked_at.as_deref(), Some("2026-07-01T10:20:00Z"));

    let running = Item {
        id: ItemId::from("btw:1"),
        position: yahui_protocol::ids::Position::from(1024),
        revision: Revision::from(0),
        turn_id: None,
        created_at: None,
        head: false,
        body: ItemBody::SideQuestion(SideQuestion { state: SideQuestionState::Running, question: Some(Body::inline("Why?")), answer: None, asked_at: None }),
    };
    assert_eq!(
        serde_json::to_value(&running).unwrap(),
        json!({"id": "btw:1", "position": "1024", "revision": "0", "kind": "side_question", "state": "running", "question": {"text": "Why?"}})
    );
    let odd: Item = exact(&json!({"id": "b2", "position": "1", "revision": "1", "kind": "side_question", "state": "abandoned"}));
    let ItemBody::SideQuestion(q) = &odd.body else { panic!("not a side question") };
    assert_eq!(q.state, SideQuestionState::Unknown("abandoned".into()));
    assert_eq!(SideQuestionState::Indeterminate.as_str(), "unknown");
}

#[test]
fn every_body_in_the_snapshot_is_valid() {
    fn walk(v: &Value, out: &mut Vec<Body>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if matches!(
                        k.as_str(),
                        "body" | "output" | "input" | "summary" | "message" | "diff" | "text"
                    ) && x.is_object()
                    {
                        if let Ok(b) = serde_json::from_value::<Body>(x.clone()) {
                            if b.text.is_some() || b.content.is_some() {
                                out.push(b);
                            }
                        }
                    }
                    walk(x, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut bodies = Vec::new();
    walk(&fixture("agent/conversation_snapshot.json"), &mut bodies);
    assert!(bodies.len() > 10);
    for b in bodies {
        assert!(b.is_valid(), "invalid body {b:?}");
    }
}

#[test]
fn large_tool_output_is_by_reference_and_read_in_chunks() {
    let s = snapshot();
    let i07 = s.items.iter().find(|i| i.id.as_str() == "i07").unwrap();
    let ItemBody::ToolCall(t) = &i07.body else {
        panic!()
    };
    let out = t.output.as_ref().unwrap();
    assert!(out.text.is_none());
    assert_eq!(out.size(), 6 * 1024 * 1024);
    assert_eq!(SizeTier::of(out.size()), SizeTier::ViewerOnly);
    assert_eq!(out.truncated.as_ref().unwrap().by.as_deref(), Some("Bash"));
    assert!(out.preview.as_ref().unwrap().len() <= PREVIEW_MAX_BYTES);

    let f = fixture("agent/intents.json");
    let req: RpcRequest<ContentReadParams> = exact(&f["content_read"]);
    assert_eq!(req.method, AGENT_CONTENT_READ);
    assert!(req.params.max_bytes <= CHUNK_MAX_BYTES);
    assert_eq!(req.params.version, out.content.as_ref().unwrap().version);
    let resp: Response<ContentReadResult> = exact(&f["content_chunk"]);
    let r = resp.outcome.unwrap();
    assert!(r.eof && r.next_offset == r.size);
    let _: RpcRequest<AgentHistoryParams> = exact(&f["history"]);
}

#[test]
fn size_tiers_are_by_bytes() {
    assert_eq!(SizeTier::of(32 * 1024), SizeTier::Whole);
    assert_eq!(SizeTier::of(32 * 1024 + 1), SizeTier::HeadTail);
    assert_eq!(SizeTier::of(1024 * 1024), SizeTier::HeadTail);
    assert_eq!(SizeTier::of(10 * 1024 * 1024), SizeTier::ViewerOnly);
    assert_eq!(SizeTier::of(10 * 1024 * 1024 + 1), SizeTier::TooLarge);
    assert!(!Body::inline("x".repeat(32 * 1024 + 1)).is_valid());
}

#[test]
fn patches_and_watch_events_round_trip() {
    for name in [
        "request_answered",
        "request_gone",
        "request_replaced",
        "streaming_answer",
        "process_exited",
    ] {
        for p in patches(name) {
            let ev = WatchEvent {
                watch_id: WatchId::new("w-1"),
                cache_epoch: "e".into(),
                seq: Seq::from(1),
                r#type: AGENT_PATCH.into(),
                data: serde_json::to_value(&p).unwrap(),
            };
            match AgentEvent::from_watch_event(&ev).unwrap() {
                AgentEvent::Patch(back) => assert_eq!(*back, p),
                other => panic!("{other:?}"),
            }
        }
    }
    // `"live": null` (process gone) differs from an absent `live` (unchanged).
    let exited = &patches("process_exited")[0];
    assert_eq!(exited.live, Some(None));
    assert_eq!(patches("request_answered")[1].live, None);
}

#[test]
fn intents_build_and_parse() {
    let f = fixture("agent/intents.json");
    for (name, kind) in [
        ("prompt", PROMPT_SUBMIT),
        ("interrupt", AGENT_INTERRUPT),
        ("answer", REQUEST_ANSWER),
    ] {
        let req: RpcRequest<CommandSubmitParams> = exact(&f[name]);
        let p = req.params;
        assert_eq!(p.kind, kind);
        let intent = AgentIntent::parse(&p.kind, &p.input).unwrap().unwrap();
        let target = AgentTarget {
            conversation_id: ConversationId::new("conv-s"),
            binding_token: BindingToken::new("bind-1"),
            runtime_epoch: Some("run-1".into()),
        };
        let built = intent.to_submit(
            MachineId::new("machine-1"),
            p.command_id.clone(),
            TerminalId::new("term-2"),
            &target,
        );
        assert_eq!(built, p, "{name}");
    }
    let q: RequestAnswer = exact(&f["answer_questions"]);
    assert_eq!(
        q.answers[0].text.as_deref(),
        Some("On disk next to the session")
    );
    // A request answered with every question at once: its questions carry
    // the record's ids, the answer names the submit option and one entry
    // per question (several options, typed text where the request
    // `types_text`); another option (the form's "Chat about this") is
    // answered alone.
    let r: Request = exact(&f["questions_request"]);
    assert_eq!((r.answer_by.clone(), r.types_text), (Some(AnswerBy::Questions), Some(true)));
    assert_eq!(r.questions.len(), 2);
    assert_eq!((r.options[0].kind.clone(), r.options[1].kind.clone()), (OptionKind::Submit, OptionKind::Decline));
    let a: RequestAnswer = exact(&f["answer_each_question"]);
    assert_eq!(a.option_id.as_str(), r.options[0].id.as_str());
    let picked: Vec<(&str, Vec<&str>, Option<&str>)> = a
        .answers
        .iter()
        .map(|x| (x.question_id.as_str(), x.option_ids.iter().map(|o| o.as_str()).collect(), x.text.as_deref()))
        .collect();
    assert_eq!(picked, vec![("q0", vec!["q0o0", "q0o1"], Some("and a log file")), ("q1", vec![], Some("Only with --debug"))]);
    let d: RequestAnswer = exact(&f["answer_decline"]);
    assert_eq!((d.option_id.as_str(), d.answers.len(), d.text.as_deref()), (r.options[1].id.as_str(), 0, None));
    let mut no_text = f["questions_request"].clone();
    no_text.as_object_mut().unwrap().remove("types_text");
    assert_eq!(exact::<Request>(&no_text).types_text, None);
    // Absent: an answer names one of `options`; an unknown word survives.
    let mut plain = f["questions_request"].clone();
    plain.as_object_mut().unwrap().remove("answer_by");
    assert_eq!(exact::<Request>(&plain).answer_by, None);
    let mut later = f["questions_request"].clone();
    later["answer_by"] = json!("fields");
    assert_eq!(exact::<Request>(&later).answer_by, Some(AnswerBy::Unknown("fields".into())));
    assert!(AgentIntent::parse("workspace.create", &json!({})).is_none());
}

/// A request the agent no longer holds (Codex's queued questions after
/// their turn ended): `lapsed` says why, and its `dismiss` option puts the
/// card away, answered alone with no answers. Absent on a request the
/// agent holds; an unknown code survives.
#[test]
fn a_lapsed_request_carries_its_code_and_the_dismiss_option() {
    let f = fixture("agent/intents.json");
    let r: Request = exact(&f["lapsed_request"]);
    assert_eq!(r.lapsed, Some(LapseReason::TurnEnded));
    assert_eq!(
        r.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(),
        [("submit", OptionKind::Submit), ("dismiss", OptionKind::Dismiss)]
    );
    let d: RequestAnswer = exact(&f["answer_dismiss"]);
    assert_eq!((d.request_id.as_str(), d.option_id.as_str(), d.answers.len(), d.text.as_deref()), (r.id.as_str(), "dismiss", 0, None));
    assert_eq!(exact::<Request>(&f["questions_request"]).lapsed, None);
    let mut later = f["lapsed_request"].clone();
    later["lapsed"] = json!("agent_restarted");
    assert_eq!(exact::<Request>(&later).lapsed, Some(LapseReason::Unknown("agent_restarted".into())));
}

#[test]
fn answer_results_cover_the_three_mismatches() {
    let f = fixture("agent/intents.json");
    let sent: Command = serde_json::from_value(f["answer_sent"].clone()).unwrap();
    let r: AnswerResult = serde_json::from_value(sent.result.unwrap()).unwrap();
    assert_eq!(r.outcome, AnswerOutcome::Sent);
    for (name, reason) in [
        ("answer_gone", NotSentReason::RequestGone),
        ("answer_changed", NotSentReason::RequestChanged),
        ("answer_unreadable", NotSentReason::DialogUnreadable),
    ] {
        let c: Command = serde_json::from_value(f[name].clone()).unwrap();
        let r: AnswerResult = exact(c.result.as_ref().unwrap());
        assert_eq!(r.outcome, AnswerOutcome::NotSent);
        assert_eq!(r.reason, Some(reason));
    }
}

/// `agent.verify_session`: an intent without input, built like the others;
/// its result names the conversation the terminal is bound to now, or why
/// nothing was bound; a refusal before any key is an ordinary refusal; the
/// capability is the intent kind listed while the session is not clear.
#[test]
fn a_session_check_round_trips() {
    let f = fixture("agent/intents.json");
    let req: RpcRequest<CommandSubmitParams> = exact(&f["verify_session"]);
    let p = req.params;
    assert_eq!(p.kind, AGENT_VERIFY_SESSION);
    assert!(is_intent_kind(&p.kind));
    let intent = AgentIntent::parse(&p.kind, &p.input).unwrap().unwrap();
    assert_eq!(intent, AgentIntent::VerifySession(VerifySession {}));
    let target = AgentTarget { conversation_id: ConversationId::new("conv-s"), binding_token: BindingToken::new("bind-1"), runtime_epoch: Some("run-1".into()) };
    assert_eq!(intent.to_submit(MachineId::new("machine-1"), p.command_id.clone(), TerminalId::new("term-2"), &target), p);

    let c: Command = serde_json::from_value(f["verify_verified"].clone()).unwrap();
    let r: VerifySessionResult = exact(c.result.as_ref().unwrap());
    assert_eq!((r.outcome, r.reason), (VerifyOutcome::Verified, None));
    assert_eq!((r.conversation_id.unwrap().as_str(), r.binding_token.unwrap().as_str()), ("conv-r", "bind-2"));
    let c: Command = serde_json::from_value(f["verify_no_match"].clone()).unwrap();
    let r: VerifySessionResult = exact(c.result.as_ref().unwrap());
    assert_eq!((r.outcome, r.reason), (VerifyOutcome::NotVerified, Some(NotVerifiedReason::NoMatch)));
    assert_eq!(r.session_id.as_deref(), Some("00000000-0000-4000-8000-000000000009"));
    assert!(r.conversation_id.is_none() && r.binding_token.is_none());
    let c: Command = serde_json::from_value(f["verify_refused_draft"].clone()).unwrap();
    assert!(matches!(Receipt::of(&c), Receipt::Refused { reason, .. } if reason == "draft_present"));
    // A reason word a later source adds survives.
    let later: VerifySessionResult = exact(&json!({"outcome": "not_verified", "reason": "panel_moved"}));
    assert_eq!(later.reason, Some(NotVerifiedReason::Unknown("panel_moved".into())));

    let caps: Capabilities = exact(&f["capabilities_session_check"]);
    assert!(caps.allows(AGENT_VERIFY_SESSION));
    assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::SessionUnclear));
    assert_eq!(caps.view_only().unavailable.get(AGENT_VERIFY_SESSION), Some(&UnavailableReason::ViewOnly));
}

#[test]
fn chat_binding_parses_both_states() {
    let f = fixture("agent/intents.json");
    let b: ChatBinding = exact(&f["chat_binding_bound"]);
    assert!(matches!(
        b,
        ChatBinding::Bound {
            follow: FollowMode::LaunchSession,
            ..
        }
    ));
    let u: ChatBinding = exact(&f["chat_binding_unavailable"]);
    assert!(matches!(u, ChatBinding::Unavailable { .. }));
}

// --- Unknown agent content ---------------------------------------------------

#[test]
fn unknown_agent_words_survive_and_reencode() {
    let f = fixture("agent/unknown_agent_content.json");
    let items: Vec<Item> = exact(&f["items"]);
    let ItemBody::ToolCall(t) = &items[0].body else {
        panic!()
    };
    // An unknown tool: the generic row, with the agent's words kept.
    assert!(t.display.is_none());
    assert_eq!(t.kind, ToolKind::Unknown("notebook".into()));
    assert!(!t.kind.is_known());
    assert_eq!(t.state.as_str(), "paused_by_policy");
    assert!(!t.state.is_final());
    let ItemBody::Notice(n) = &items[1].body else {
        panic!()
    };
    assert_eq!(n.level.as_ref().unwrap().as_str(), "suggestion");
    assert_eq!(n.ephemeral, Some(true));
    // An unknown record kind reaches the fallback as `unsupported`.
    let ItemBody::Unsupported(u) = &items[2].body else {
        panic!()
    };
    assert_eq!(u.label, "realtime_item");
    let ItemBody::Unsupported(e) = &items[3].body else {
        panic!()
    };
    assert_eq!((e.encrypted, e.preview.as_ref()), (Some(true), None));

    let r: Request = exact(&f["request"]);
    assert_eq!(r.kind.as_str(), "network_access");
    assert_eq!(
        r.options[0].kind,
        OptionKind::Unknown("allow_for_turn".into())
    );
    let p: Plan = exact(&f["plan"]);
    assert_eq!(p.kind.as_str(), "phases");
    assert_eq!(p.entries[0].status.as_str(), "deferred");
}

#[test]
fn a_limit_says_whether_the_agent_goes_on_by_itself() {
    let scheduled: LimitState = exact(&json!({
        "resets_at": "2026-12-09T16:00:00Z", "continues_at": "2026-12-09T16:00:00Z",
        "auto_continue": "scheduled", "message": "Usage limit reached"
    }));
    assert_eq!(scheduled.auto_continue, Some(AutoContinue::Scheduled));
    let unknown: LimitState = exact(&json!({"resets_at": "2026-12-09T16:00:00Z", "auto_continue": "unknown"}));
    assert_eq!(unknown.auto_continue, Some(AutoContinue::Indeterminate));
    assert!(unknown.auto_continue.as_ref().unwrap().is_known());
    let cancelled: LimitState = exact(&json!({"auto_continue": "cancelled"}));
    assert_eq!(cancelled.auto_continue, Some(AutoContinue::Cancelled));
    // The limit has reset; the agent waits for the user's word.
    let awaiting: LimitState = exact(&json!({"resets_at": "2026-12-09T16:00:00Z", "auto_continue": "awaiting_user"}));
    assert_eq!(awaiting.auto_continue, Some(AutoContinue::AwaitingUser));
    assert!(awaiting.auto_continue.as_ref().unwrap().is_known());
    // Absent: the agent never goes on by itself (Codex).
    let never: LimitState = exact(&json!({"resets_at": "2026-12-09T16:00:00Z"}));
    assert_eq!(never.auto_continue, None);
    // A word this version does not know survives.
    let later: LimitState = exact(&json!({"auto_continue": "continuing"}));
    assert_eq!(later.auto_continue, Some(AutoContinue::Unknown("continuing".into())));
}

#[test]
fn fallback_preview_is_bounded_and_masks_secrets() {
    let f = fixture("agent/unknown_agent_content.json");
    let p = fallback_preview(&f["raw_record"]);
    assert!(p.lines().count() <= PREVIEW_MAX_LINES);
    assert!(p.len() <= PREVIEW_MAX_BYTES);
    assert!(!p.contains("abc"), "{p}");
    assert!(p.contains("hidden"));
    let big = json!({"text": "x".repeat(10_000)});
    assert!(fallback_preview(&big).len() <= PREVIEW_MAX_BYTES);
    let nested = fallback_preview(&json!({"a": {"signature": "zzz"}}));
    assert!(!nested.contains("zzz"));
}

#[test]
fn yahui_vocabularies_are_closed() {
    // Source and client are one build: an item kind Yahui does not define is
    // a bug, not agent content, and fails to decode.
    let bad = json!({"id": "x", "position": "1", "revision": "1", "kind": "voice_session"});
    assert!(serde_json::from_value::<Item>(bad).is_err());
}

// --- Reducer -----------------------------------------------------------------

#[test]
fn snapshot_installs_in_position_order() {
    let st = ConversationState::from_snapshot(snapshot()).unwrap();
    let ids: Vec<&str> = st.items().iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids.first(), Some(&"i01"));
    assert_eq!(ids.last(), Some(&"i33"));
    assert_eq!(st.turns().last().unwrap().id.as_str(), "t4");
    assert_eq!(st.turn_items("t1").len(), 16);
    let live = st.live().unwrap();
    assert_eq!(live.request_for_tool("i33").unwrap().id.as_str(), "req-1");
    // A child's request surfaces in the parent with its identity.
    let from_child: Vec<_> = live.requests_of_task("task-1").collect();
    assert_eq!(from_child.len(), 1);
    assert_eq!(
        from_child[0].requester.as_ref().unwrap().name.as_deref(),
        Some("Explore gateway reader")
    );
    let task = live.task("task-1").unwrap();
    assert_eq!(task.launched_by.as_ref().unwrap().as_str(), "i11");
    assert_eq!(
        task.child_conversation.as_ref().unwrap().as_str(),
        "conv-c1-sub1"
    );
    assert!(st.capabilities().allows(REQUEST_ANSWER));
    assert_eq!(
        st.capabilities().reason("config.set"),
        Some(UnavailableReason::NotSupported)
    );
}

#[test]
fn request_asked_then_answered() {
    let mut st = small();
    assert!(st.is_pending("req-A"));
    for p in patches("request_answered") {
        st.apply_patch(&p).unwrap();
    }
    assert!(!st.is_pending("req-A"));
    let t = tool(&st, "i2");
    assert_eq!(t.state, ToolState::Succeeded);
    assert_eq!(t.decision.unwrap().outcome, RequestOutcome::Allowed);
    assert_eq!(st.revision().as_str(), "42");
}

#[test]
fn request_asked_then_gone() {
    let mut st = small();
    for p in patches("request_gone") {
        st.apply_patch(&p).unwrap();
    }
    assert!(st.live().unwrap().requests.is_empty());
    assert_eq!(tool(&st, "i2").state, ToolState::Interrupted);
    assert_eq!(
        st.turn("t1").unwrap().outcome,
        Some(TurnOutcome::Interrupted)
    );
}

#[test]
fn request_asked_then_replaced() {
    let mut st = small();
    for p in patches("request_replaced") {
        st.apply_patch(&p).unwrap();
    }
    assert!(!st.is_pending("req-A"));
    assert!(st.is_pending("req-B"));
    assert_eq!(
        tool(&st, "i2").decision.unwrap().outcome,
        RequestOutcome::Replaced
    );
    assert_eq!(
        st.live()
            .unwrap()
            .request_for_tool("i3")
            .unwrap()
            .id
            .as_str(),
        "req-B"
    );
}

#[test]
fn streaming_answer_appends_then_settles() {
    let mut st = small();
    let ps = patches("streaming_answer");
    st.apply_patch(&ps[0]).unwrap();
    st.apply_patch(&ps[1]).unwrap();
    st.apply_patch(&ps[2]).unwrap();
    let i4 = st.item("i4").unwrap();
    assert_eq!(text_of(i4), "Build directory");
    assert_eq!(i4.revision.as_str(), "3");
    st.apply_patch(&ps[3]).unwrap();
    assert_eq!(text_of(st.item("i4").unwrap()), "Build directory removed.");
    assert_eq!(st.turn("t1").unwrap().state, TurnState::Ended);
}

#[test]
fn append_on_a_stale_revision_keeps_the_last_good_state() {
    let mut st = small();
    let ps = patches("streaming_answer");
    st.apply_patch(&ps[0]).unwrap();
    let before = st.clone();
    // Skip ps[1]: base revisions no longer match.
    let mut p = ps[2].clone();
    p.base_revision = Revision::from(41);
    let err = st.apply_patch(&p).unwrap_err();
    assert!(matches!(err, AgentStateError::AppendBase { .. }), "{err}");
    assert_eq!(st, before);
    // A patch for the wrong base revision is refused as a whole.
    let err = st.apply_patch(&ps[3]).unwrap_err();
    assert!(matches!(err, AgentStateError::BaseRevisionMismatch { .. }));
    assert_eq!(st, before);
}

/// Every part of a patch is applied or none: removals, upserts, turns, the
/// live state and the revision stay as they were when a later append fails;
/// an upsert older than the item it replaces is ignored, and an append may
/// follow an upsert of the same item in one patch.
#[test]
fn a_patch_failing_late_changes_nothing_and_older_upserts_are_ignored() {
    let mut st = small();
    let ps = patches("streaming_answer");
    let before = st.clone();
    let mut p = ps[0].clone();
    p.removed_items = vec!["i1".into()];
    p.appends = ps[1].appends.clone();
    p.appends[0].base_revision = Revision::from(7);
    assert!(matches!(st.apply_patch(&p).unwrap_err(), AgentStateError::AppendBase { .. }));
    assert_eq!(st, before);

    // The same with a good append: the upserted i4 takes the text at once.
    let mut p = ps[0].clone();
    p.appends = ps[1].appends.clone();
    st.apply_patch(&p).unwrap();
    assert_eq!(text_of(st.item("i4").unwrap()), "Build ");
    assert!(st.item("i1").is_some());

    // An upsert at an older revision keeps the newer item; a removed one is gone.
    let mut older = ps[0].clone();
    older.base_revision = st.revision().clone();
    older.revision = Revision::from(99);
    older.items.retain(|i| i.id.as_str() == "i4");
    older.removed_items = vec!["i1".into()];
    older.live = None;
    st.apply_patch(&older).unwrap();
    assert_eq!(text_of(st.item("i4").unwrap()), "Build ");
    assert!(st.item("i1").is_none());
    assert_eq!(st.revision().as_str(), "99");
}

#[test]
fn append_cannot_target_a_referenced_body_or_grow_past_the_inline_limit() {
    let mut st = small();
    let ps = patches("streaming_answer");
    st.apply_patch(&ps[0]).unwrap();
    let mut p = ps[1].clone();
    p.appends[0].block = 3;
    assert!(matches!(
        st.apply_patch(&p).unwrap_err(),
        AgentStateError::AppendTarget { .. }
    ));
    let mut p = ps[1].clone();
    p.appends[0].text = "x".repeat(INLINE_MAX_BYTES as usize + 1);
    assert!(matches!(
        st.apply_patch(&p).unwrap_err(),
        AgentStateError::AppendTooLarge { .. }
    ));
}

#[test]
fn process_exit_unbinds_and_clears_live_state() {
    let mut st = small();
    st.apply_patch(&patches("process_exited")[0]).unwrap();
    assert!(st.live().is_none());
    assert!(st.conversation().binding.is_none());
    assert!(!st.is_pending("req-A"));
    assert_eq!(
        st.capabilities().reason(PROMPT_SUBMIT),
        Some(UnavailableReason::NotBound)
    );
    // History stays.
    assert_eq!(st.items().len(), 2);
}

#[test]
fn history_merge_keeps_newer_revisions_and_checks_generation() {
    let mut st = small();
    st.apply_patch(&patches("request_answered")[0]).unwrap();
    let older_i2 = fixture("agent/small_snapshot.json")["items"][1].clone();
    let earlier = json!({
        "id": "i0", "position": "50", "revision": "1", "kind": "boundary", "reason": "resumed"
    });
    let page: AgentHistoryResult = serde_json::from_value(json!({
        "generation": "g1",
        "items": [earlier, older_i2],
        "page": {"has_more": false, "index_state": "ready"}
    }))
    .unwrap();
    st.merge_history(page.clone()).unwrap();
    assert_eq!(st.items()[0].id.as_str(), "i0");
    assert_eq!(
        tool(&st, "i2").state,
        ToolState::Running,
        "older revision ignored"
    );
    assert!(!st.page().has_more);
    let mut wrong = page;
    wrong.generation = "g2".into();
    assert!(matches!(
        st.merge_history(wrong).unwrap_err(),
        AgentStateError::GenerationMismatch { .. }
    ));
}

#[test]
fn reset_and_mismatches_require_a_new_watch() {
    let st = small();
    let r = AgentReset {
        conversation_id: ConversationId::new("conv-s"),
        generation: "g2".into(),
        reason: "file_rewritten".into(),
    };
    assert!(matches!(st.apply_reset(&r), AgentStateError::Reset { .. }));
    let mut st = small();
    let mut p = patches("request_gone")[0].clone();
    p.conversation_id = ConversationId::new("other");
    assert!(matches!(
        st.apply_patch(&p).unwrap_err(),
        AgentStateError::ConversationMismatch { .. }
    ));
    let mut p = patches("request_gone")[0].clone();
    p.generation = "g0".into();
    assert!(matches!(
        st.apply_patch(&p).unwrap_err(),
        AgentStateError::GenerationMismatch { .. }
    ));
}

#[test]
fn positions_compare_numerically() {
    use yahui_protocol::Position;
    let a = Position::parse("900").unwrap();
    let b = Position::parse("1000").unwrap();
    assert_eq!(a.numeric_cmp(&b), std::cmp::Ordering::Less);
    assert_eq!(
        Position::parse("0042")
            .unwrap()
            .numeric_cmp(&Position::parse("42").unwrap()),
        std::cmp::Ordering::Equal
    );
}

// --- Sign-in (live.auth) -----------------------------------------------------

#[test]
fn live_auth_round_trips_and_is_absent_when_fine() {
    let base = json!({"activity": {"state": "idle", "observed_at": "2026-12-03T10:00:00Z", "freshness": "live"}});
    let fine: LiveState = exact(&base);
    assert!(fine.auth.is_none());
    let mut v = base.clone();
    v["auth"] = json!({"state": "signed_out", "detail": "Login expired · Please run /login"});
    let a = exact::<LiveState>(&v).auth.unwrap();
    assert_eq!(a.state, AuthStatus::SignedOut);
    assert_eq!(a.detail.as_deref(), Some("Login expired · Please run /login"));
    assert_eq!((a.url, a.code), (None, None));
    // Reserved for later actions (open a link, copy a code): carried, not used.
    v["auth"] = json!({"state": "signing_in", "url": "https://login.example.com/device", "code": "ABCD-EFGH"});
    let a = exact::<LiveState>(&v).auth.unwrap();
    assert_eq!(a.state, AuthStatus::SigningIn);
    assert_eq!(a.code.as_deref(), Some("ABCD-EFGH"));
    // A state word Yahui does not know yet survives.
    v["auth"] = json!({"state": "verification_required"});
    assert_eq!(exact::<LiveState>(&v).auth.unwrap().state.as_str(), "verification_required");
}

/// Sub-agents waiting on their own background work run; one with no
/// follow-up neither runs nor has ended; the main session's activity stays
/// idle and Stop is not offered (03.03 §7.1, §7.3).
#[test]
fn sub_agent_states_group_and_leave_the_main_activity_idle() {
    let f = fixture("agent/subagents_main_idle.json");
    let live: LiveState = exact(&f["live"]);
    assert_eq!(live.activity.state, ActivityState::Idle);
    assert_eq!(live.activity.label, None);
    let states: Vec<&TaskState> = live.tasks.iter().map(|t| &t.state).collect();
    assert_eq!(
        states,
        [&TaskState::WaitingBackground, &TaskState::WaitingBackground, &TaskState::Completed, &TaskState::Running]
    );
    assert!(states.iter().all(|s| s.is_known()));
    // The shell runs; the agents waiting on background work neither run
    // nor are finished.
    assert_eq!(live.tasks.iter().filter(|t| t.state.is_running()).count(), 1);
    assert_eq!(live.tasks.iter().filter(|t| t.state.is_final()).count(), 1);
    let waiting = live.task("task-a1").unwrap();
    assert!(!waiting.state.is_running() && !waiting.state.is_final());
    // The work it waits on: a shell it started, owned by its task.
    let shell = live.task("bsh-a1").unwrap();
    assert_eq!(shell.kind, TaskKind::BackgroundShell);
    assert_eq!(shell.parent_task_id.as_ref(), Some(&waiting.id));
    assert_eq!((shell.launched_by.as_ref(), shell.child_conversation.as_ref()), (None, None));
    assert!(live.tasks.iter().all(|t| matches!(t.kind, TaskKind::Subagent | TaskKind::BackgroundAgent | TaskKind::BackgroundShell)));
    // Every other word is running, `unknown` and words not known included.
    for w in ["pending", "running", "waiting", "unknown", "exited"] {
        assert!(TaskState::from(w).is_running(), "{w}");
    }
    for w in ["waiting_background", "completed", "failed", "stopped", "interrupted", "ended"] {
        assert!(!TaskState::from(w).is_running(), "{w}");
    }
    // Over, with no outcome stated: final, in the finished group.
    assert!(TaskState::from("ended").is_final());

    let caps: Capabilities = exact(&f["capabilities"]);
    assert!(caps.allows("prompt.submit"));
    assert!(!caps.allows("agent.interrupt"));
    assert_eq!(caps.unavailable.get("agent.interrupt"), Some(&UnavailableReason::NotWorking));

    let notices: Vec<Item> = exact(&f["notices"]);
    let ItemBody::TaskNotice(n) = &notices[0].body else { panic!() };
    assert_eq!(n.state, TaskState::WaitingBackground);
}

#[test]
fn skill_display_and_shell_origin_round_trip() {
    let d: ToolDisplay = exact(&json!({"type": "skill", "name": "release-notes", "args": "--since v1.2"}));
    assert_eq!(d, ToolDisplay::Skill { name: "release-notes".into(), args: Some("--since v1.2".into()) });
    let bare: ToolDisplay = exact(&json!({"type": "skill", "name": "changelog"}));
    assert_eq!(bare, ToolDisplay::Skill { name: "changelog".into(), args: None });
    let o: TurnOrigin = exact(&json!({"kind": "shell", "item_id": "t:user_shell@1"}));
    assert_eq!(o.kind, TurnOriginKind::Shell);
}

// --- Outbox: the only Yahui-owned state -------------------------------------

fn record(state: CommandState, id: &str, result: Option<Value>) -> Command {
    serde_json::from_value(json!({
        "id": id, "kind": "request.answer", "state": state.as_str(),
        "created_at": "t", "dispatch_deadline": "t", "updated_at": "t",
        "target": {"terminal_id": "term-2"}, "result": result, "error": null
    }))
    .unwrap()
}

fn answer(req: &str) -> AgentIntent {
    AgentIntent::Answer(RequestAnswer {
        request_id: RequestId::new(req),
        option_id: OptionId::new("o-yes"),
        text: None,
        answers: vec![],
    })
}

fn prompt(text: &str) -> AgentIntent {
    AgentIntent::Prompt(PromptSubmit {
        text: text.into(),
        attachments: vec![],
        delivery: None,
        force: false,
    })
}

fn delivered(id: &str, kind: &str) -> Command {
    let mut c = record(CommandState::Submitted, id, Some(json!({})));
    c.kind = kind.into();
    c
}

/// A patch that adds a user message (and optionally sets the activity).
fn user_patch(st: &ConversationState, id: &str, position: &str, text: &str, activity: Option<&str>) -> AgentPatch {
    let base = st.revision().clone();
    let next = Revision::from(base.to_u64().unwrap() + 1);
    let mut p = AgentPatch::new(ConversationId::new("conv-s"), "g1", base, next);
    p.items = vec![exact(&json!({
        "id": id, "position": position, "revision": "1", "kind": "user_message",
        "blocks": [{"type": "text", "body": {"text": text}}]
    }))];
    if let Some(a) = activity {
        let mut live = st.live().cloned().unwrap();
        live.activity.state = ActivityState::from(a);
        live.requests.clear();
        p.live = Some(Some(live));
    }
    p
}

#[test]
fn outbox_answer_stays_until_the_agent_stops_asking() {
    let mut st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("cmd-1"), answer("req-A"), &st);
    ob.on_command(&record(CommandState::Submitted, "cmd-1", Some(json!({"outcome": "sent"}))));
    ob.settle(&st);
    assert!(ob.answer_for("req-A").is_some(), "keys pressed, request still shown");
    st.apply_patch(&patches("request_answered")[0]).unwrap();
    ob.settle(&st);
    assert!(ob.get("cmd-1").is_none(), "the record now shows the outcome");
}

#[test]
fn outbox_not_sent_answer_leaves_at_once() {
    let st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("cmd-2"), answer("req-A"), &st);
    let f = fixture("agent/intents.json");
    let mut c: Command = serde_json::from_value(f["answer_changed"].clone()).unwrap();
    c.id = CommandId::new("cmd-2");
    ob.on_command(&c);
    assert_eq!(ob.get("cmd-2").unwrap().answer.as_ref().unwrap().reason, Some(NotSentReason::RequestChanged));
    ob.settle(&st);
    assert!(ob.get("cmd-2").is_none());
}

#[test]
fn outbox_unknown_outcome_is_kept_and_never_settled_by_text() {
    let mut st = small();
    let mut ob = Outbox::default();
    let f = fixture("agent/intents.json");
    let req: RpcRequest<CommandSubmitParams> = serde_json::from_value(f["prompt"].clone()).unwrap();
    let intent = AgentIntent::parse(&req.params.kind, &req.params.input).unwrap().unwrap();
    ob.track(req.params.command_id.clone(), intent, &st);
    let c: Command = serde_json::from_value(f["prompt_unknown"].clone()).unwrap();
    ob.on_command(&c);
    // The same text appearing in the record is not proof.
    st.apply_patch(&user_patch(&st, "i9", "900", "Also run the linter.", None)).unwrap();
    ob.settle(&st);
    let e = ob.get("cmd-prompt-1").unwrap();
    assert!(e.is_unknown());
    assert_eq!(e.receipt(), Receipt::Unknown { resolved: false, typed: false });
    // Resolved by the user: the record says so, the entry is dismissed.
    let mut r = c.clone();
    r.resolved_at = Some("2026-11-26T10:01:00Z".into());
    ob.on_command(&r);
    assert_eq!(ob.get("cmd-prompt-1").unwrap().receipt(), Receipt::Unknown { resolved: true, typed: false });
    assert!(ob.dismiss("cmd-prompt-1").is_some());
    assert!(ob.is_empty());
}

/// The text typed into the agent's input box and the submit key not pressed
/// (`error.details {failed_step: "submit", typed: true}`, 03.03 §7.3): the
/// receipt says so, so the GUI can say the text waits in the box.
#[test]
fn an_unknown_outcome_says_when_the_text_was_typed_and_not_submitted() {
    let f = fixture("agent/intents.json");
    let mut c: Command = serde_json::from_value(f["prompt_unknown"].clone()).unwrap();
    assert_eq!(Receipt::of(&c), Receipt::Unknown { resolved: false, typed: false });
    let e = c.error.as_mut().unwrap();
    e.details = Some(serde_json::from_value(json!({"failed_step": "submit", "typed": true, "reason": "request_pending"})).unwrap());
    assert_eq!(Receipt::of(&c), Receipt::Unknown { resolved: false, typed: true });
    c.resolved_at = Some("2026-11-26T10:01:00Z".into());
    assert_eq!(Receipt::of(&c), Receipt::Unknown { resolved: true, typed: true });
}

/// Two prompts with the same text, shown by two messages whose ids sort the
/// other way round from their positions: each takes the earliest message
/// in timeline order not taken yet.
#[test]
fn outbox_prompts_settle_in_timeline_order_not_id_order() {
    let mut st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("p1"), prompt("again"), &st);
    ob.track(CommandId::new("p2"), prompt("again"), &st);
    ob.on_command(&delivered("p1", PROMPT_SUBMIT));
    ob.on_command(&delivered("p2", PROMPT_SUBMIT));
    st.apply_patch(&user_patch(&st, "z-first", "300", "again", None)).unwrap();
    st.apply_patch(&user_patch(&st, "a-second", "400", "again", None)).unwrap();
    ob.settle(&st);
    assert_eq!(ob.shown("p1").map(|i| i.as_str()), Some("z-first"));
    assert_eq!(ob.shown("p2").map(|i| i.as_str()), Some("a-second"));
}

#[test]
fn outbox_delivered_prompt_stays_until_the_record_shows_it() {
    let mut st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("p1"), prompt("Fix it\r\nplease "), &st);
    ob.track(CommandId::new("p2"), prompt("Fix it\nplease"), &st);
    ob.on_command(&delivered("p1", PROMPT_SUBMIT));
    ob.settle(&st);
    assert_eq!(ob.get("p1").unwrap().receipt(), Receipt::Delivered);
    assert!(ob.get("p2").unwrap().receipt() == Receipt::Pending);
    // An earlier message with the same text (before the send) does not count.
    let mut old = st.clone();
    old.apply_patch(&user_patch(&st, "i0", "50", "Fix it\nplease", None)).unwrap();
    ob.settle(&old);
    assert!(ob.get("p1").is_some());
    // Another text does not count.
    st.apply_patch(&user_patch(&st, "i3", "300", "something else", None)).unwrap();
    ob.settle(&st);
    assert!(ob.get("p1").is_some());
    // The agent recorded it: the entry leaves, the item is named.
    st.apply_patch(&user_patch(&st, "i4", "400", "Fix it\nplease", None)).unwrap();
    ob.settle(&st);
    assert!(ob.get("p1").is_none());
    assert_eq!(ob.shown("p1").map(|i| i.as_str()), Some("i4"));
    // The second, identical prompt is not shown by the same item.
    ob.on_command(&delivered("p2", PROMPT_SUBMIT));
    ob.settle(&st);
    assert!(ob.get("p2").is_some());
    st.apply_patch(&user_patch(&st, "i5", "500", "Fix it\nplease", None)).unwrap();
    ob.settle(&st);
    assert_eq!(ob.shown("p2").map(|i| i.as_str()), Some("i5"));
}

/// A patch that only sets the activity and the agent's held messages.
fn live_patch(st: &ConversationState, activity: &str, queue: &[(&str, &str)]) -> AgentPatch {
    let base = st.revision().clone();
    let next = Revision::from(base.to_u64().unwrap() + 1);
    let mut p = AgentPatch::new(ConversationId::new("conv-s"), "g1", base, next);
    let mut live = st.live().cloned().unwrap();
    live.activity.state = ActivityState::from(activity);
    live.requests.clear();
    live.queue = queue
        .iter()
        .enumerate()
        .map(|(i, (t, d))| serde_json::from_value(json!({"id": format!("q{i}"), "text": {"text": t}, "delivery": d})).unwrap())
        .collect();
    p.live = Some(Some(live));
    p
}

#[test]
fn outbox_prompt_held_by_the_agent_reads_queued_then_steering_then_settles() {
    let mut st = small();
    let mut ob = Outbox::default();
    st.apply_patch(&live_patch(&st, "working", &[])).unwrap();
    ob.track(CommandId::new("p1"), prompt("Also check the\nlinter please"), &st);
    ob.on_command(&delivered("p1", PROMPT_SUBMIT));
    ob.settle(&st);
    assert_eq!(ob.get("p1").unwrap().queue, None, "not held (yet): today's Delivered");
    // The agent shows it held, its lines run together as a screen shows them.
    st.apply_patch(&live_patch(&st, "working", &[("Also check the linter please", "queued")])).unwrap();
    assert!(ob.settle(&st));
    assert_eq!(ob.get("p1").unwrap().queue, Some(Delivery::Queued));
    assert!(!ob.settle(&st), "nothing changed");
    // After the steer gesture.
    st.apply_patch(&live_patch(&st, "working", &[("Also check the linter please", "steer")])).unwrap();
    assert!(ob.settle(&st));
    assert_eq!(ob.get("p1").unwrap().queue, Some(Delivery::Steer));
    // The record shows it: settled.
    st.apply_patch(&user_patch(&st, "i9", "900", "Also check the\nlinter please", None)).unwrap();
    st.apply_patch(&live_patch(&st, "working", &[])).unwrap();
    assert!(ob.settle(&st));
    assert!(ob.get("p1").is_none());
}

/// A patch that sets the agent's held messages as given (`id`, `text`, `delivery`?, `command_id`?).
fn queue_patch(st: &ConversationState, queue: Value) -> AgentPatch {
    let base = st.revision().clone();
    let next = Revision::from(base.to_u64().unwrap() + 1);
    let mut p = AgentPatch::new(ConversationId::new("conv-s"), "g1", base, next);
    let mut live = st.live().cloned().unwrap();
    live.activity.state = ActivityState::from("working");
    live.queue = serde_json::from_value(queue).unwrap();
    p.live = Some(Some(live));
    p
}

/// Two delivered prompts of the same text, p1 then p2.
fn two_sends(t: &str) -> (ConversationState, Outbox) {
    let mut st = small();
    let mut ob = Outbox::default();
    st.apply_patch(&live_patch(&st, "working", &[])).unwrap();
    for id in ["p1", "p2"] {
        ob.track(CommandId::new(id), prompt(t), &st);
        ob.on_command(&delivered(id, PROMPT_SUBMIT));
    }
    (st, ob)
}

fn held_two(ob: &Outbox) -> (Option<Delivery>, Option<Delivery>) {
    (ob.get("p1").unwrap().queue.clone(), ob.get("p2").unwrap().queue.clone())
}

/// A held message whose text only starts the same as a send's is not that send.
#[test]
fn outbox_held_message_prefix_collision_holds_no_send() {
    let (mut st, mut ob) = two_sends("Please also list the largest file.");
    st.apply_patch(&queue_patch(&st, json!([{"id": "q0", "text": {"text": "Please also list the"}, "delivery": "queued"}]))).unwrap();
    ob.settle(&st);
    assert_eq!(held_two(&ob), (None, None));
}

/// Held messages and sends pair at most one to one, as the chat page pairs
/// them: a held message naming its command pairs with that send only; one
/// naming none by its exact text (white space collapsed, no prefix); only
/// `queued` and `steer` are held messages.
#[test]
fn outbox_held_messages_pair_by_command_then_exact_text_one_to_one() {
    const T: &str = "Please also list the largest file.";
    let (mut st, mut ob) = two_sends(T);
    let held = held_two;
    // Same text, naming the later send: that send only, not the earlier one with the same text.
    st.apply_patch(&queue_patch(&st, json!([{"id": "q0", "text": {"text": T}, "delivery": "queued", "command_id": "p2"}]))).unwrap();
    ob.settle(&st);
    assert_eq!(held(&ob), (None, Some(Delivery::Queued)), "same-text duplicates: by command");
    // Another command's message with the same text: neither.
    st.apply_patch(&queue_patch(&st, json!([{"id": "q0", "text": {"text": T}, "delivery": "queued", "command_id": "other"}]))).unwrap();
    ob.settle(&st);
    assert_eq!(held(&ob), (None, None));
    // One held message without a command, two sends of its text: the earlier only.
    st.apply_patch(&queue_patch(&st, json!([{"id": "q0", "text": {"text": T}, "delivery": "steer"}]))).unwrap();
    ob.settle(&st);
    assert_eq!(held(&ob), (Some(Delivery::Steer), None));
    // A delivery word other than queued or steer, or none: not held.
    st.apply_patch(&queue_patch(&st, json!([{"id": "q0", "text": {"text": T}, "delivery": "queue"}, {"id": "q1", "text": {"text": T}}]))).unwrap();
    ob.settle(&st);
    assert_eq!(held(&ob), (None, None), "unknown delivery");
}

#[test]
fn outbox_prompt_the_agent_neither_holds_nor_shows_after_its_turn_is_unseen() {
    let mut st = small();
    let mut ob = Outbox::default();
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    ob.track(CommandId::new("p1"), prompt("tidy up"), &st);
    ob.on_command(&delivered("p1", PROMPT_SUBMIT));
    ob.settle(&st);
    assert!(!ob.get("p1").unwrap().unseen, "the agent has not worked since: not yet");
    st.apply_patch(&live_patch(&st, "working", &[("tidy up", "queued")])).unwrap();
    ob.settle(&st);
    assert!(!ob.get("p1").unwrap().unseen);
    // The turn ended; the agent holds it no more and recorded nothing (a stop put it back into its box).
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    assert!(ob.settle(&st));
    let e = ob.get("p1").unwrap();
    assert!(e.unseen && e.queue.is_none());
    assert!(ob.dismiss("p1").is_some(), "the user can let it go");
    // A late record still settles one that was not dismissed.
    ob.track(CommandId::new("p2"), prompt("tidy up"), &st);
    ob.on_command(&delivered("p2", PROMPT_SUBMIT));
    st.apply_patch(&live_patch(&st, "working", &[])).unwrap();
    ob.settle(&st);
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    ob.settle(&st);
    assert!(ob.get("p2").unwrap().unseen);
    st.apply_patch(&user_patch(&st, "i9", "900", "tidy up", None)).unwrap();
    ob.settle(&st);
    assert!(ob.get("p2").is_none());
}

/// The client stopped following a send before its record was final: the
/// entry is held as unconfirmed ("Couldn't confirm delivery"), not removed;
/// the record showing it settles it as for a delivered prompt; a steer stays
/// until dismissed (it leaves on delivery alone); a stop leaves once the
/// agent no longer works; a final record arriving later clears the state.
#[test]
fn outbox_unconfirmed_send_is_held_then_settled_by_the_record() {
    let mut st = small();
    st.apply_patch(&live_patch(&st, "working", &[])).unwrap();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("p1"), prompt("look again"), &st);
    ob.track(CommandId::new("p2"), prompt("never shown"), &st);
    ob.track(CommandId::new("s1"), AgentIntent::Steer(Steer {}), &st);
    ob.track(CommandId::new("x1"), AgentIntent::Interrupt(Interrupt {}), &st);
    ob.track(CommandId::new("p3"), prompt("late record"), &st);
    for id in ["p1", "p2", "s1", "x1", "p3"] {
        assert!(ob.unconfirmed(id, "source_lost"));
    }
    assert!(!ob.unconfirmed("p1", "source_lost"), "no change");
    assert!(!ob.unconfirmed("nope", "source_lost"), "untracked");
    ob.settle(&st);
    for id in ["p1", "p2", "s1", "x1", "p3"] {
        let e = ob.get(id).unwrap();
        assert_eq!(e.unconfirmed.as_deref(), Some("source_lost"), "{id}");
        assert_eq!(e.receipt(), Receipt::Pending);
    }
    // The record shows p1: settled and named, as a delivered prompt.
    st.apply_patch(&user_patch(&st, "i9", "900", "look again", None)).unwrap();
    assert!(ob.settle(&st));
    assert!(ob.get("p1").is_none());
    assert_eq!(ob.shown("p1").map(|i| i.as_str()), Some("i9"));
    // The agent no longer works: the stop leaves; the rest stay held.
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    ob.settle(&st);
    assert!(ob.get("x1").is_none());
    assert!(ob.get("p2").is_some_and(|e| e.unconfirmed.is_some() && !e.unseen));
    assert!(ob.get("s1").is_some_and(|e| e.unconfirmed.is_some()));
    // A final record arriving later replaces the state (delivered).
    ob.on_command(&delivered("p3", PROMPT_SUBMIT));
    let e = ob.get("p3").unwrap();
    assert_eq!((e.unconfirmed.clone(), e.receipt()), (None, Receipt::Delivered));
    assert!(!ob.unconfirmed("p3", "limit_passed"), "a final record is not unconfirmed");
    // A retry takes the entry out and can put it back.
    let e = ob.dismiss("p2").unwrap();
    ob.put_back(e);
    assert!(ob.get("p2").is_some_and(|e| e.unconfirmed.is_some()));
}

/// A patch that adds a command row (the agent's record of a slash command).
fn command_patch(st: &ConversationState, id: &str, position: &str, name: &str, args: &str) -> AgentPatch {
    let base = st.revision().clone();
    let next = Revision::from(base.to_u64().unwrap() + 1);
    let mut p = AgentPatch::new(ConversationId::new("conv-s"), "g1", base, next);
    p.items = vec![exact(&json!({"id": id, "position": position, "revision": "1", "kind": "command", "name": name, "args": args}))];
    p
}

/// A delivered command leaves the outbox at once (03.03 §9: the agent
/// records no user message for it): `/model` opens a picker that is closed
/// without a choice (nothing recorded, no work), `/goal …` gets a command
/// row later. Neither waits for anything.
#[test]
fn outbox_delivered_command_leaves_at_once() {
    let mut st = small();
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("m1"), prompt("/model"), &st);
    ob.track(CommandId::new("g1"), prompt("/goal Say the word fig once."), &st);
    ob.settle(&st);
    assert_eq!(ob.get("m1").unwrap().receipt(), Receipt::Pending, "on its way: it stays");
    ob.on_command(&delivered("m1", PROMPT_SUBMIT));
    ob.on_command(&delivered("g1", PROMPT_SUBMIT));
    assert!(ob.settle(&st));
    assert!(ob.get("m1").is_none(), "delivered, nothing recorded, no work: gone");
    assert!(ob.get("g1").is_none());
}

/// An unconfirmed command (the client stopped following it before its
/// record was final) settles into the agent's own command row for it, which
/// names it; another command's row is evidence the agent went on (it
/// leaves, unnamed).
#[test]
fn outbox_unconfirmed_command_settles_into_the_agents_command_row() {
    let mut st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("g1"), prompt("/goal Say the word fig once."), &st);
    ob.track(CommandId::new("g2"), prompt("/goal Say the word plum once."), &st);
    assert!(ob.unconfirmed("g1", "source_lost"));
    ob.settle(&st);
    assert!(ob.get("g1").is_some(), "no evidence yet: it stays");
    st.apply_patch(&command_patch(&st, "c:9", "920", "/goal", "Say the word fig once.")).unwrap();
    ob.settle(&st);
    assert!(ob.get("g1").is_none());
    assert_eq!(ob.shown("g1").map(|i| i.as_str()), Some("c:9"));
    assert!(ob.unconfirmed("g2", "source_lost"));
    st.apply_patch(&command_patch(&st, "c:10", "930", "/model", "")).unwrap();
    ob.settle(&st);
    assert!(ob.get("g2").is_none());
    assert_eq!(ob.shown("g2"), None);
}

/// An unconfirmed command the agent records no row for leaves on the
/// agent's other evidence: something recorded after it.
#[test]
fn outbox_unconfirmed_command_without_a_row_leaves_on_other_evidence() {
    let mut st = small();
    st.apply_patch(&live_patch(&st, "idle", &[])).unwrap();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("s1"), prompt("/status"), &st);
    assert!(ob.unconfirmed("s1", "source_lost"));
    ob.settle(&st);
    assert!(ob.get("s1").is_some(), "no evidence yet: it stays");
    st.apply_patch(&user_patch(&st, "i9", "930", "next question", None)).unwrap();
    ob.settle(&st);
    assert!(ob.get("s1").is_none());
}

#[test]
fn outbox_refused_stays_until_dismissed_and_a_stop_until_the_agent_stops() {
    let mut st = small();
    let mut ob = Outbox::default();
    ob.track(CommandId::new("p1"), prompt("x"), &st);
    let mut refused = record(CommandState::Failed, "p1", None);
    refused.kind = PROMPT_SUBMIT.into();
    refused.error = Some(serde_json::from_value(json!({
        "code": "agent_blocked", "message": "the agent waits in a dialog", "retry": "user_action",
        "details": {"reason": "at_terminal_prompt"}
    })).unwrap());
    ob.on_command(&refused);
    ob.settle(&st);
    assert_eq!(
        ob.get("p1").unwrap().receipt(),
        Receipt::Refused { reason: "at_terminal_prompt".into(), message: "the agent waits in a dialog".into(), overridable: false, diagnosis: None }
    );
    assert!(ob.dismiss("p1").is_some());

    // A delivered stop stays while the agent works.
    let working = user_patch(&st, "i7", "700", "go", Some("working"));
    st.apply_patch(&working).unwrap();
    ob.track(CommandId::new("s1"), AgentIntent::Interrupt(Interrupt {}), &st);
    ob.on_command(&delivered("s1", AGENT_INTERRUPT));
    ob.settle(&st);
    assert!(ob.get("s1").is_some());
    let idle = user_patch(&st, "i8", "800", "later", Some("idle"));
    st.apply_patch(&idle).unwrap();
    ob.settle(&st);
    assert!(ob.get("s1").is_none());
}

#[test]
fn reread_wire_shape_and_view_only_keeps_it() {
    let p: AgentRereadParams = serde_json::from_value(json!({
        "machine_id": "m1", "conversation_id": "c1", "generation": "g.0", "item_id": "gap512"
    }))
    .unwrap();
    assert_eq!(p.item_id.as_str(), "gap512");
    let r = AgentRereadResult { outcome: RereadOutcome::NotRecovered, reason: Some(RereadReason::StillUnreadable), generation: "g.0".into() };
    assert_eq!(serde_json::to_value(&r).unwrap(), json!({"outcome": "not_recovered", "reason": "still_unreadable", "generation": "g.0"}));
    let ok: AgentRereadResult = serde_json::from_value(json!({"outcome": "recovered", "generation": "g.1"})).unwrap();
    assert_eq!(ok.outcome, RereadOutcome::Recovered);
    assert_eq!(ok.reason, None);
    // Reading again types nothing: a device that may only view keeps it.
    let caps = Capabilities { available: vec![PROMPT_SUBMIT.into(), AGENT_REREAD.into()], unavailable: Default::default(), attachments: None, gate_command: None, overridable: Vec::new() };
    let vo = caps.view_only();
    assert_eq!(vo.available, vec![AGENT_REREAD.to_owned()]);
    assert_eq!(vo.reason(PROMPT_SUBMIT), Some(UnavailableReason::ViewOnly));
}

#[test]
fn tool_call_images_round_trip_and_are_omitted_when_empty() {
    // A read of an image: the result's note is the output, its image a block by reference.
    let with: Item = exact(&json!({
        "id": "i1", "position": "100", "revision": "1",
        "kind": "tool_call", "call_id": "c1", "name": "Read", "tool_kind": "read", "state": "succeeded",
        "output": {"text": "Read image (1x1)"},
        "images": [
            {"content": {"id": "c100-1", "version": "g", "size": 70, "mime": "image/png"}, "mime": "image/png", "width": 1, "height": 1},
            {"mime": "image/webp"},
            {"path": "/w/shot.png"}
        ],
        "display": {"type": "read", "path": "/w/a.png", "media": "image"}
    }));
    let ItemBody::ToolCall(t) = &with.body else { panic!("a tool call") };
    assert_eq!(t.output.as_ref().and_then(|b| b.text.as_deref()), Some("Read image (1x1)"));
    assert_eq!(t.images.len(), 3);
    assert_eq!(t.images[0].content.as_ref().map(|c| c.size), Some(70));
    assert_eq!((t.images[0].width, t.images[0].height), (Some(1), Some(1)));
    assert!(t.images[1].content.is_none() && t.images[2].path.as_deref() == Some("/w/shot.png"));

    // No images: the key is absent on the wire, and an absent key reads as none.
    let without: Item = exact(&json!({
        "id": "i2", "position": "200", "revision": "1",
        "kind": "tool_call", "call_id": "c2", "name": "Bash", "tool_kind": "execute", "state": "succeeded",
        "output": {"text": "ok"}
    }));
    let ItemBody::ToolCall(t) = &without.body else { panic!("a tool call") };
    assert!(t.images.is_empty());
    assert!(serde_json::to_value(&without).unwrap().get("images").is_none());
}

// --- Context breakdown (info.context.breakdown) -----------------------------

#[test]
fn context_breakdown_is_a_reference_in_info_and_its_content_round_trips() {
    // In `info`: when and at which reading, and where the breakdown is.
    let info: SessionInfo = exact(&json!({"context": {
        "used_tokens": 15799, "window_tokens": 200000, "window_estimated": true,
        "breakdown": {"observed_at": "2026-12-06T10:00:00.000Z", "at_used_tokens": 15799,
            "content": {"id": "c4096-1a2b", "version": "g1", "size": 900, "mime": "application/json"}}}}));
    let b = info.context.as_ref().unwrap().breakdown.as_ref().unwrap();
    assert_eq!((b.observed_at.as_str(), b.at_used_tokens, b.content.size), ("2026-12-06T10:00:00.000Z", Some(15799), 900));
    // Before any reading: no `at_used_tokens`.
    let first: ContextBreakdownRef = exact(&json!({"observed_at": "2026-12-06T09:00:00.000Z",
        "content": {"id": "c0-1", "version": "g1", "size": 10, "mime": "application/json"}}));
    assert_eq!(first.at_used_tokens, None);
    // No report: the key is absent, and an absent key reads as none.
    let without: ContextUsage = exact(&json!({"used_tokens": 1000}));
    assert!(without.breakdown.is_none());
    assert!(serde_json::to_value(&without).unwrap().get("breakdown").is_none());

    // The content: categories in the report's order, deferred rows marked,
    // detail lists omitted when empty, an unknown kind kept verbatim.
    let c: ContextBreakdown = exact(&json!({
        "used_tokens": 15800, "window_tokens": 272000, "estimated": true,
        "categories": [
            {"kind": "system_prompt", "label": "System prompt", "tokens": 1800, "percent": 0.6},
            {"kind": "system_tools", "label": "System tools (deferred)", "tokens": 4400, "percent": 1.6, "deferred": true},
            {"kind": "messages", "label": "Messages", "tokens": 5000, "percent": 1.8},
            {"kind": "free", "label": "Free space", "tokens": 223200, "percent": 82.1},
            {"kind": "autocompact_buffer", "label": "Autocompact buffer", "tokens": 33000, "percent": 12.1},
            {"kind": "plugin_hooks", "label": "Plugin hooks", "tokens": 12}
        ],
        "memory_files": [{"name": "/Users/example/.claude/CLAUDE.md", "source": "User", "tokens": 476}],
        "skills": [{"name": "release-notes", "source": "User", "tokens": 480}, {"name": "and 5 more", "tokens": 260}],
        "mcp_servers": [{"name": "demo-notes", "tokens": 396, "count": 30}]
    }));
    assert_eq!(c.categories[1].deferred, Some(true));
    assert_eq!(c.categories[0].kind, ContextCategoryKind::SystemPrompt);
    assert_eq!(c.categories[5].kind.as_str(), "plugin_hooks");
    assert!(!c.categories[5].kind.is_known());
    assert!(c.agents.is_empty() && c.mcp_tools.is_empty());
    assert_eq!(c.mcp_servers[0].count, Some(30));
    let wire = serde_json::to_value(&c).unwrap();
    assert!(wire.get("agents").is_none() && wire.get("mcp_tools").is_none());
}

/// Send anyway (03.03 §9 "Send anyway"): `force` on `prompt.submit` is
/// carried when true and left out when false; an older input without it
/// reads as not forced.
#[test]
fn a_forced_prompt_carries_force_and_an_ordinary_one_leaves_it_out() {
    let f = fixture("agent/intents.json");
    let req: RpcRequest<CommandSubmitParams> = exact(&f["prompt_forced"]);
    let Some(Ok(AgentIntent::Prompt(p))) = AgentIntent::parse(&req.params.kind, &req.params.input) else { panic!("{req:?}") };
    assert!(p.force);
    assert_eq!(AgentIntent::Prompt(p.clone()).input(), req.params.input, "re-encodes exactly");

    let plain = PromptSubmit { force: false, ..p };
    let v = serde_json::to_value(&plain).unwrap();
    assert!(v.get("force").is_none(), "{v}");
    let back: PromptSubmit = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert!(!back.force);
}

/// A refusal says whether the message may be sent anyway
/// (`error.details.overridable`) and, for a screen the reader did not
/// recognise, what it looked like (`error.details.diagnosis`); the GUI
/// decides by these fields, never by the reason word.
#[test]
fn a_refusal_says_whether_it_may_be_sent_anyway_and_what_the_screen_looked_like() {
    let f = fixture("agent/intents.json");
    let unknown: Command = exact(&f["prompt_refused_screen_unknown"]);
    assert_eq!(
        Receipt::of(&unknown),
        Receipt::Refused {
            reason: "screen_unknown".into(),
            message: "the agent's screen is not recognised; nothing was typed".into(),
            overridable: true,
            diagnosis: Some(ScreenDiagnosis {
                screen_shape: "rule(─,full) / prompt(›,bold, faint text) / rule(─,full) / status(coloured) / hints".into(),
                agent_version: Some("0.174.0".into()),
            }),
        }
    );
    let draft: Command = exact(&f["prompt_refused_draft"]);
    assert!(matches!(Receipt::of(&draft), Receipt::Refused { ref reason, overridable: true, diagnosis: None, .. } if reason == "draft_present"));

    // Without the keys (every other refusal): not overridable, no diagnosis.
    let mut plain = draft.clone();
    plain.error.as_mut().unwrap().details = Some(serde_json::from_value(json!({"reason": "binding_changed"})).unwrap());
    assert!(matches!(Receipt::of(&plain), Receipt::Refused { overridable: false, diagnosis: None, .. }));
    // A diagnosis this build cannot read is dropped, not an error.
    plain.error.as_mut().unwrap().details = Some(serde_json::from_value(json!({"reason": "screen_unknown", "overridable": true, "diagnosis": "rule"})).unwrap());
    assert!(matches!(Receipt::of(&plain), Receipt::Refused { overridable: true, diagnosis: None, .. }));
    // A version is optional.
    let d: ScreenDiagnosis = serde_json::from_value(json!({"screen_shape": "rule(─,full) / hints"})).unwrap();
    assert_eq!(d.agent_version, None);
    assert_eq!(serde_json::to_value(&d).unwrap(), json!({"screen_shape": "rule(─,full) / hints"}));
}

/// The capabilities name the intents that may be sent anyway while they are
/// unavailable; a device that may only view gets none.
#[test]
fn capabilities_name_what_may_be_sent_anyway_and_a_viewer_gets_none() {
    let f = fixture("agent/intents.json");
    let caps: Capabilities = exact(&f["capabilities_draft"]);
    assert_eq!(caps.reason(PROMPT_SUBMIT), Some(UnavailableReason::DraftPresent));
    assert!(caps.may_force(PROMPT_SUBMIT));
    assert!(!caps.may_force(SETTING_SET), "only a message is sent anyway");
    let viewer = caps.view_only();
    assert!(viewer.overridable.is_empty() && !viewer.may_force(PROMPT_SUBMIT));
    let v = serde_json::to_value(&viewer).unwrap();
    assert!(v.get("overridable").is_none(), "left out when empty: {v}");
}

/// Which reasons a message may be sent anyway for (03.03 §9 "Send
/// anyway"): Yahui's own reading of the screen or state, and nothing else.
#[test]
fn only_yahuis_reading_of_the_screen_or_state_may_be_overridden() {
    let table = [
        ("view_only", false),
        ("dialog_unreadable", true),
        ("agent_busy", true),
        ("at_terminal_prompt", true),
        ("offline", false),
        ("signed_out", true),
        ("not_supported", false),
        ("not_bound", false),
        ("status_unknown", true),
        ("read_only_child", false),
        ("binding_changed", false),
        ("not_working", false),
        ("not_ready", false),
        ("input_busy", false),
        ("outcome_unknown", false),
        ("draft_present", true),
        ("request_pending", false),
        ("menu_open", true),
        ("screen_unknown", true),
        ("answer_in_terminal", false),
        ("session_moved", false),
        ("session_unclear", false),
        ("session_unverified", false),
        ("nothing_held", false),
    ];
    for (word, overridable) in table {
        let r: UnavailableReason = serde_json::from_value(json!(word)).unwrap_or_else(|e| panic!("{word}: {e}"));
        assert_eq!(r.overridable(), overridable, "{word}");
    }
}
