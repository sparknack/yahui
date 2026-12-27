mod common;

use common::{exact, fixture, stable};
use serde_json::{json, Value};
use yahui_protocol::catalog::*;
use yahui_protocol::command::*;
use yahui_protocol::hub::*;
use yahui_protocol::jsonrpc::*;
use yahui_protocol::methods::{KnownRequest, ServerNotification};
use yahui_protocol::terminal::*;
use yahui_protocol::version::*;
use yahui_protocol::{ApiErrorCode, Retry};

// --- Documentation examples (architecture §5.1, §6.2, §8.1) ----------------

#[test]
fn doc_hello_request() {
    let req: Request<HelloParams> = exact(&fixture("docs/hello_request.json"));
    assert_eq!(req.method, "session.hello");
    assert_eq!(req.params.protocols["catalog"], VersionRange::new(1, 1));
    // The client also offers "agent"; this crate keeps it in the map.
    assert!(req.params.protocols.contains_key("agent"));
}

#[test]
fn doc_hello_response() {
    let resp: Response<HelloResult> = exact(&fixture("docs/hello_response.json"));
    let r = resp.outcome.unwrap();
    assert_eq!(r.protocols["terminal"], 1);
    assert_eq!(r.connection.route, Route::Lan);
    assert_eq!(r.limits.max_message_bytes, 4 * 1024 * 1024);
}

#[test]
fn doc_catalog_watch() {
    let req: Request<CatalogParams> = exact(&fixture("docs/catalog_watch_request.json"));
    assert_eq!(req.params.machine_id.as_str(), "machine-1");
    // The doc snapshot omits `terminals`; it decodes as empty and re-encodes explicitly.
    let v = fixture("docs/catalog_watch_response.json");
    let resp: Response<CatalogWatchResult> = stable(&v);
    let r = resp.outcome.unwrap();
    assert_eq!(r.seq.as_str(), "0");
    assert!(r.snapshot.terminals.is_empty());
    let mut expected = v.clone();
    expected["result"]["snapshot"]["terminals"] = json!([]);
    assert_eq!(
        serde_json::to_value(Response::ok("req-2", r)).unwrap(),
        expected
    );
}

#[test]
fn doc_command_submit_agent_kind_passes_through() {
    let req: Request<CommandSubmitParams> = exact(&fixture("docs/command_submit_prompt.json"));
    assert_eq!(req.params.kind, "prompt.submit");
    assert_eq!(
        req.params.target.terminal_id.as_ref().unwrap().as_str(),
        "term-1"
    );
    assert_eq!(
        req.params.preconditions.runtime_epoch.as_deref(),
        Some("run-1")
    );
    assert_eq!(
        req.params.preconditions.extra["pane_binding_token"],
        "binding-1"
    );
    // Not a management command: no typed view, no error.
    assert!(req.params.management().unwrap().is_none());
}

// --- Envelope and errors ------------------------------------------------------

#[test]
fn business_error() {
    let resp: Response<Value> = exact(&fixture("messages/error_business.json"));
    let err = resp.outcome.unwrap_err();
    assert_eq!(err.code, BUSINESS_ERROR);
    let api = err.api_error().unwrap();
    assert_eq!(api.code, ApiErrorCode::TargetStale);
    assert_eq!(api.retry, Retry::AfterResync);
    assert_eq!(RpcError::business(&api), err);
}

#[test]
fn business_error_unknown_code_kept() {
    let v = fixture("messages/error_unknown_code.json");
    let resp: Response<Value> = exact(&v);
    let api = resp.outcome.unwrap_err().api_error().unwrap();
    assert_eq!(api.code, ApiErrorCode::Unknown("quota_exhausted_v9".into()));
    assert!(!api.code.is_known());
    assert_eq!(api.details.unwrap()["limit"], 3);
}

#[test]
fn standard_errors() {
    let resp: Response<Value> = exact(&fixture("messages/error_method_not_found.json"));
    let err = resp.outcome.unwrap_err();
    assert_eq!(err.code, METHOD_NOT_FOUND);
    assert!(err.api_error().is_none());
    let resp: Response<Value> = exact(&fixture("messages/error_parse_null_id.json"));
    assert!(resp.id.is_none());
}

#[test]
fn response_shape_is_enforced() {
    let both = json!({"jsonrpc":"2.0","id":"a","result":{},"error":{"code":1,"message":"x"}});
    assert!(serde_json::from_value::<Response>(both).is_err());
    let neither = json!({"jsonrpc":"2.0","id":"a"});
    assert!(serde_json::from_value::<Response>(neither).is_err());
    let null_result = json!({"jsonrpc":"2.0","id":"a","result":null});
    let r: Response = serde_json::from_value(null_result.clone()).unwrap();
    assert_eq!(r.outcome, Ok(Value::Null));
    assert_eq!(serde_json::to_value(&r).unwrap(), null_result);
    let wrong_version = json!({"jsonrpc":"1.0","id":"a","method":"m","params":{}});
    assert!(serde_json::from_value::<Request>(wrong_version).is_err());
}

#[test]
fn message_classification() {
    let m: Message = serde_json::from_value(fixture("docs/hello_request.json")).unwrap();
    assert!(matches!(m, Message::Request(_)));
    let m: Message = serde_json::from_value(fixture("docs/hello_response.json")).unwrap();
    assert!(matches!(m, Message::Response(_)));
    let v = fixture("messages/unknown_notification.json");
    let m: Message = serde_json::from_value(v.clone()).unwrap();
    assert!(matches!(m, Message::Notification(_)));
    assert_eq!(serde_json::to_value(&m).unwrap(), v);
}

#[test]
fn unknown_fields_in_envelopes_are_ignored() {
    let v = json!({"jsonrpc":"2.0","id":"r","method":"catalog.get","params":{"machine_id":"m","hint":"x"},"observation":{"trace":"t"}});
    let req: Request<CatalogParams> = serde_json::from_value(v).unwrap();
    assert_eq!(req.params.machine_id.as_str(), "m");
}

#[test]
fn caller_envelope() {
    // Absent: a local, fully trusted caller; not encoded.
    let v = json!({"jsonrpc":"2.0","id":"r","method":"catalog.get","params":{"machine_id":"m"}});
    let req: Request<CatalogParams> = exact(&v);
    assert!(req.caller.is_none());
    // Present: added by a hub when forwarding.
    let fwd = req.clone().with_caller(Caller {
        client_id: "c-7".into(),
        permission: Permission::Read,
        device: None,
        local: false,
    });
    let mut expected = v.clone();
    expected["caller"] = json!({"client_id":"c-7","permission":"read"});
    assert_eq!(serde_json::to_value(&fwd).unwrap(), expected);
    let back: Request<CatalogParams> = exact(&expected);
    let caller = back.caller.unwrap();
    assert!(!caller.may_write());
    let ctl: Caller =
        serde_json::from_value(json!({"client_id":"c","permission":"control"})).unwrap();
    assert!(ctl.may_write());
    // Unknown permission words survive and are read-only.
    let odd: Caller =
        serde_json::from_value(json!({"client_id":"c","permission":"owner2"})).unwrap();
    assert_eq!(odd.permission, Permission::Unknown("owner2".into()));
    assert!(!odd.may_write());
    // The untyped request and the message classifier keep it too.
    let m: Message = serde_json::from_value(expected.clone()).unwrap();
    let Message::Request(r) = m else { panic!() };
    assert_eq!(r.caller.as_ref().unwrap().client_id, "c-7");
}

#[test]
fn revisions_are_decimal_strings() {
    assert!(serde_json::from_value::<WatchClosed>(json!({"reason":"x"})).is_ok());
    let bad = json!({"watch_id":"w","cache_epoch":"c","seq":3,"type":"t","data":{}});
    assert!(
        serde_json::from_value::<WatchEvent>(bad).is_err(),
        "numeric seq rejected"
    );
    let bad = json!({"watch_id":"w","cache_epoch":"c","seq":"-1","type":"t","data":{}});
    assert!(
        serde_json::from_value::<WatchEvent>(bad).is_err(),
        "non-decimal seq rejected"
    );
}

// --- Hub ----------------------------------------------------------------------

#[test]
fn machines_watch() {
    let req: Request<MachinesWatchParams> = exact(&fixture("messages/machines_watch_request.json"));
    assert_eq!(req.method, "machines.watch");
    let resp: Response<MachinesWatchResult> =
        exact(&fixture("messages/machines_watch_response.json"));
    let ms = resp.outcome.unwrap().snapshot.machines;
    assert!(!ms[0].needs_catalog_upgrade());
    assert!(ms[1].needs_catalog_upgrade());
    assert_eq!(ms[1].upgrade_required[0].too_old, vec![Party::Source]);
    // The gateway version is listed whether or not the catalog protocol is usable.
    assert_eq!(
        ms[0].gateway_version.as_deref(),
        Some("0.0.8 (1a2b3c4d5e6f)")
    );
    assert_eq!(
        ms[1].gateway_version.as_deref(),
        Some("0.0.5 (0a1b2c3d4e5f)")
    );
    assert!(ms.iter().all(|m| !m.extra.contains_key("gateway_version")));
    // A machine whose source said none: absent, and written back without it.
    assert_eq!(ms[2].gateway_version, None);
    assert!(serde_json::to_value(&ms[2])
        .unwrap()
        .get("gateway_version")
        .is_none());
    assert_eq!(ms[2].extra["ssh_profile_hint"], "laptop.local");
    assert_eq!(
        ms[2].last_error.as_ref().unwrap().code,
        ApiErrorCode::HostKeyChanged
    );
    assert_eq!(ms[3].transport, Transport::Unknown("mosh".into()));
    assert_eq!(
        ms[3].connection,
        ConnectionState::Unknown("sleeping".into())
    );
}

#[test]
fn machines_changed() {
    let n: Notification<WatchEvent> = exact(&fixture("messages/machines_changed_event.json"));
    match n.params.typed().unwrap() {
        WatchEventData::MachinesChanged(list) => {
            assert_eq!(list.machines[0].connection, ConnectionState::Reconnecting);
            // A reconnecting machine keeps its last connection's version.
            assert_eq!(
                list.machines[0].gateway_version.as_deref(),
                Some("0.0.8 (1a2b3c4d5e6f)")
            );
        }
        other => panic!("{other:?}"),
    }
}

// --- Catalog --------------------------------------------------------------------

#[test]
fn catalog_snapshot_roundtrip_preserves_unknowns() {
    let snap: CatalogSnapshot = exact(&fixture("catalog_snapshot.json"));
    let core = snap
        .runtimes
        .iter()
        .find(|r| r.id.as_str() == "rt-core")
        .unwrap();
    assert_eq!(core.backend, Backend::HerdrCore);
    assert_eq!(core.extra["future_field"]["nested"][2], 3);
    let herdr = snap
        .runtimes
        .iter()
        .find(|r| r.id.as_str() == "rt-herdr")
        .unwrap();
    assert_eq!(herdr.backend_version.as_deref(), Some("0.9.5"));
    assert!(!herdr.extra.contains_key("backend_version"));
    // A runtime that has not reported a version: absent, and written back without it.
    assert_eq!(core.backend_version, None);
    assert!(serde_json::to_value(core)
        .unwrap()
        .get("backend_version")
        .is_none());
    // The ratios a runtime keeps; none beyond (0, 1): absent, and written back without it.
    assert_eq!(herdr.ratio_range, Some(RatioRange::new(0.1, 0.9)));
    assert!(!herdr.extra.contains_key("ratio_range"));
    assert!(herdr.ratio_range.as_ref().is_some_and(|r| r.contains(0.1) && r.contains(0.9) && !r.contains(0.05)));
    assert_eq!(core.ratio_range, None);
    assert!(serde_json::to_value(core)
        .unwrap()
        .get("ratio_range")
        .is_none());
    let pane4 = snap
        .panes
        .iter()
        .find(|p| p.id.as_str() == "pane-4")
        .unwrap();
    assert!(matches!(pane4.content, PaneContent::Unknown(_)));
    let term2 = snap
        .terminals
        .iter()
        .find(|t| t.id.as_str() == "term-2")
        .unwrap();
    let status = term2.status.as_ref().unwrap();
    assert_eq!(status.state, "thinking-hard");
    assert_eq!(status.known_state(), KnownState::Unknown);
    assert_eq!(status.known_reason(), Some(KnownReason::Other));
    assert_eq!(status.extra["progress"], 0.4);
}

#[test]
fn catalog_mute_flags_roundtrip() {
    let snap: CatalogSnapshot = exact(&fixture("catalog_snapshot.json"));
    let tab = |id: &str| snap.tabs.iter().find(|t| t.id.as_str() == id).unwrap();
    let term = |id: &str| snap.terminals.iter().find(|t| t.id.as_str() == id).unwrap();
    assert!(tab("tab-1").muted);
    assert!(!tab("tab-1").extra.contains_key("muted"));
    assert!(term("term-3").muted);
    assert!(!term("term-3").extra.contains_key("muted"));
    // Not muted: absent on the wire, and written back without the key.
    assert!(!tab("tab-2").muted);
    assert!(serde_json::to_value(tab("tab-2"))
        .unwrap()
        .get("muted")
        .is_none());
    assert!(!term("term-1").muted);
    assert!(serde_json::to_value(term("term-1"))
        .unwrap()
        .get("muted")
        .is_none());
}

#[test]
fn catalog_get() {
    let req: Request<CatalogParams> = exact(&fixture("messages/catalog_get_request.json"));
    assert_eq!(req.method, "catalog.get");
    let resp = json!({"jsonrpc":"2.0","id":"req-11","result":{"cache_epoch":"cache-1","snapshot":fixture("catalog_snapshot.json")}});
    let r: Response<CatalogGetResult> = exact(&resp);
    assert_eq!(r.outcome.unwrap().snapshot.terminals.len(), 5);
    let watch = json!({"jsonrpc":"2.0","id":"req-2","result":{"watch_id":"w","cache_epoch":"c","seq":"0","snapshot":fixture("catalog_snapshot.json")}});
    let _: Response<CatalogWatchResult> = exact(&watch);
}

#[test]
fn catalog_patch_event() {
    let n: Notification<WatchEvent> = exact(&fixture("messages/catalog_patch_event.json"));
    let typed = n.params.typed().unwrap();
    let WatchEventData::CatalogPatch(p) = &typed else {
        panic!()
    };
    assert_eq!(p.deletes[0].entity, EntityKind::Pane);
    // typed -> envelope reproduces the same params
    let rebuilt = typed.clone().into_event(
        n.params.watch_id.clone(),
        n.params.cache_epoch.clone(),
        n.params.seq.clone(),
    );
    assert_eq!(rebuilt, n.params);
    // also through the generic WatchEvent<CatalogPatch>
    let _: WatchEvent<CatalogPatch> =
        exact(&fixture("messages/catalog_patch_event.json")["params"]);
}

#[test]
fn watch_closed_and_unknown_watch_type() {
    let n: Notification<WatchEvent> = exact(&fixture("messages/watch_closed_event.json"));
    assert_eq!(
        n.params.typed().unwrap(),
        WatchEventData::WatchClosed(WatchClosed {
            reason: "resync_required".into()
        })
    );
    let n: Notification<WatchEvent> = exact(&fixture("messages/watch_unknown_type_event.json"));
    let typed = n.params.typed().unwrap();
    assert!(matches!(&typed, WatchEventData::Unknown { r#type, .. } if r#type == "catalog.hint"));
    assert_eq!(typed.to_data(), n.params.data);
}

#[test]
fn watch_close() {
    let v = fixture("messages/watch_close.json");
    let _: Request<WatchCloseParams> = exact(&v["request"]);
    let _: Response<WatchCloseResult> = exact(&v["response"]);
}

#[test]
fn server_notifications_dispatch() {
    for (name, check) in [
        ("messages/catalog_patch_event.json", "watch"),
        ("messages/endpoints_changed.json", "endpoints"),
        ("messages/command_updated_notification.json", "command"),
        ("messages/unknown_notification.json", "unknown"),
    ] {
        let v = fixture(name);
        let n: Notification = serde_json::from_value(v.clone()).unwrap();
        let typed = ServerNotification::parse(&n).unwrap();
        let ok = matches!(
            (&typed, check),
            (ServerNotification::WatchEvent(_), "watch")
                | (ServerNotification::EndpointsChanged(_), "endpoints")
                | (ServerNotification::CommandUpdated(_), "command")
                | (ServerNotification::Unknown { .. }, "unknown")
        );
        assert!(ok, "{name}: {typed:?}");
        assert_eq!(
            serde_json::to_value(typed.to_notification()).unwrap(),
            v,
            "{name}"
        );
    }
    let view = &fixture("messages/terminal_view_events.json")["notifications"][0];
    let n: Notification = serde_json::from_value(view.clone()).unwrap();
    assert!(matches!(
        ServerNotification::parse(&n).unwrap(),
        ServerNotification::TerminalViewEvent(_)
    ));
}

// --- Commands ---------------------------------------------------------------------

#[test]
fn command_submit_management() {
    let req: Request<CommandSubmitParams> = exact(&fixture("messages/command_submit_split.json"));
    let sub = req.params.management().unwrap().unwrap();
    assert_eq!(sub.runtime_id.as_str(), "rt-herdr");
    assert_eq!(sub.runtime_epoch, "run-1");
    assert!(matches!(
        &sub.command,
        ManagementCommand::PaneSplit(PaneSplit {
            terminal: SplitTerminal::New { .. },
            ..
        })
    ));
    assert_eq!(sub.to_params(), req.params);
}

#[test]
fn command_records() {
    let resp: Response<Command> = exact(&fixture("messages/command_submit_response.json"));
    let cmd = resp.outcome.unwrap();
    assert_eq!(cmd.state, CommandState::Submitted);
    assert_eq!(
        cmd.management_result().unwrap().unwrap(),
        ManagementResult::PaneSplit(PaneSplitResult {
            pane_id: "pane-9".into(),
            terminal_id: "term-9".into()
        })
    );
    let _: Request<CommandGetParams> = exact(&fixture("messages/command_get_request.json"));
    let resp: Response<Command> = exact(&fixture("messages/command_get_failed_response.json"));
    let cmd = resp.outcome.unwrap();
    assert_eq!(cmd.state, CommandState::Failed);
    assert_eq!(cmd.error.unwrap().code, ApiErrorCode::CommandNotSupported);
    let n: Notification<Command> = exact(&fixture("messages/command_updated_notification.json"));
    assert_eq!(n.params.state, CommandState::OutcomeUnknown);
    assert!(n.params.management_result().is_none());
}

#[test]
fn worktree_list() {
    let v = fixture("messages/worktree_list.json");
    let _: Request<WorktreeListParams> = exact(&v["request"]);
    let resp: Response<WorktreeListResult> = exact(&v["response"]);
    let list = resp.outcome.unwrap().worktrees;
    assert_eq!(list.len(), 3);
    assert!(list[2].branch.is_none());
}

// --- Terminal ---------------------------------------------------------------------

#[test]
fn terminal_view_open_close() {
    let v = fixture("messages/terminal_view_open.json");
    let req: Request<TerminalViewOpenParams> = exact(&v["request"]);
    assert!(req.params.geometry_valid());
    assert!(
        matches!(req.params.target(), Some(TerminalViewTarget::Tab(t)) if t.as_str() == "tab-1")
    );
    // The view's theme is given with the open, like its size.
    assert_eq!(
        (req.params.theme.appearance.as_str(), req.params.theme.background.as_str()),
        ("light", "#ffffff")
    );
    assert_eq!(req.params.theme.palette.len(), 8);
    let mut themeless = v["request"]["params"].clone();
    themeless.as_object_mut().unwrap().remove("theme");
    assert!(
        serde_json::from_value::<TerminalViewOpenParams>(themeless).is_err(),
        "an open without a theme is refused"
    );
    let req: Request<TerminalViewOpenParams> = exact(&v["request_terminal"]);
    assert!(
        matches!(req.params.target(), Some(TerminalViewTarget::Terminal(t)) if t.as_str() == "term-2")
    );
    // Exactly one target.
    let mut both = req.params.clone();
    both.tab_id = Some("tab-1".into());
    assert!(both.target().is_none());
    let mut neither = req.params.clone();
    neither.terminal_id = None;
    assert!(neither.target().is_none());
    let mut small = req.params.clone();
    small.cols = 1;
    assert!(!small.geometry_valid());
    // Each terminal's own size, for a view that takes sizes per terminal.
    let req: Request<TerminalViewOpenParams> = exact(&v["request_sized"]);
    assert!(req.params.geometry_valid());
    assert_eq!(req.params.theme.appearance, "dark");
    assert_eq!(req.params.terminals.len(), 3);
    assert_eq!(
        (req.params.terminals[2].terminal_id.as_str(), req.params.terminals[2].cols, req.params.terminals[2].rows),
        ("term-5", 40, 11)
    );
    let mut tiny = req.params.clone();
    tiny.terminals[0].rows = 1;
    assert!(!tiny.geometry_valid(), "every terminal's size is inside the bounds");

    let resp: Response<TerminalViewOpenResult> = exact(&v["response"]);
    let r = resp.outcome.unwrap();
    assert_eq!(r.input_seq.as_str(), "0");
    assert_eq!(r.mode, ViewMode::Rendered);
    assert_eq!(r.terminals.len(), 2);
    assert_eq!(r.terminals[1].cols, Some(60));
    assert!(r.visibility, "the backend keeps hidden views connected");
    assert!(r.read_selection, "the backend reads selections");
    let resp: Response<TerminalViewOpenResult> = exact(&v["response_stream"]);
    let r = resp.outcome.unwrap();
    assert_eq!(r.mode, ViewMode::Stream);
    assert!(r.tab_id.is_none());
    assert_eq!(r.terminals[0].cols, None);
    assert!(!r.visibility, "absent: an older source, or a backend without hidden views");
    assert!(!r.read_selection, "absent: a stream view, or a backend without it");
    assert!(!r.terminal_sizes, "absent: one size for the whole view");
    let resp: Response<TerminalViewOpenResult> = exact(&v["response_sized"]);
    let r = resp.outcome.unwrap();
    assert!(r.terminal_sizes, "the view takes a size per terminal");
    assert_eq!(r.terminals[0].cols, Some(120));
    // An unknown mode is kept.
    let mut raw = v["response_stream"]["result"].clone();
    raw["mode"] = json!("braille");
    let r: TerminalViewOpenResult = serde_json::from_value(raw).unwrap();
    assert_eq!(r.mode, ViewMode::Unknown("braille".into()));

    let v = fixture("messages/terminal_view_close.json");
    let _: Request<TerminalViewCloseParams> = exact(&v["request"]);
    let _: Response<TerminalViewCloseResult> = exact(&v["response"]);
}

#[test]
fn terminal_view_read_selection() {
    let v = fixture("messages/terminal_view_read_selection.json");
    let req: Request<TerminalViewReadSelectionParams> = exact(&v["request"]);
    assert_eq!(req.method, "terminal.view.read_selection");
    assert_eq!(req.params.terminal_id.as_str(), "term-1");
    assert_eq!(req.params.anchor, CellPoint { row: 120, col: 4 });
    assert_eq!(req.params.cursor, CellPoint { row: 122, col: 17 });
    assert_eq!(req.params.content_revision, Some(42));
    // Without a content revision (read as the rows are now); the cells may
    // come in either order.
    let req: Request<TerminalViewReadSelectionParams> = exact(&v["request_live"]);
    assert_eq!(req.params.content_revision, None);
    assert!(req.params.anchor.row > req.params.cursor.row);
    let resp: Response<TerminalViewReadSelectionResult> = exact(&v["response"]);
    assert_eq!(
        resp.outcome.unwrap().text,
        "cargo test --workspace --all-features\n  ok"
    );
    let resp: Response<TerminalViewReadSelectionResult> = exact(&v["refused"]);
    let api = resp.outcome.unwrap_err().api_error().unwrap();
    assert_eq!(api.code, ApiErrorCode::ContentStale);
    assert_eq!(api.retry, Retry::Never);
    // A known request; routed by its view, not by a machine.
    let raw: Request = serde_json::from_value(v["request"].clone()).unwrap();
    let k = KnownRequest::parse(&raw).unwrap();
    assert!(matches!(k, KnownRequest::TerminalViewReadSelection(_)));
    assert!(k.machine_id().is_none());
    // Both cells are required.
    let mut bad = v["request"].clone();
    bad["params"].as_object_mut().unwrap().remove("cursor");
    let bad: Request = serde_json::from_value(bad).unwrap();
    assert!(KnownRequest::parse(&bad).is_err());
}

#[test]
fn terminal_view_send_inputs() {
    let v = fixture("messages/terminal_view_send.json");
    let mut kinds = Vec::new();
    for r in v["requests"].as_array().unwrap() {
        let req: Request<TerminalViewSendParams> = exact(r);
        req.params.input.validate().unwrap();
        assert_eq!(
            req.params.terminal_id.is_some(),
            req.params.input.targets_terminal()
        );
        kinds.push(match &req.params.input {
            TerminalViewInput::Focus { .. } => "focus",
            TerminalViewInput::Resize { terminals, .. } => {
                assert!(terminals.is_empty() || terminals.len() == 2, "{terminals:?}");
                "resize"
            }
            TerminalViewInput::Theme(_) => "theme",
            TerminalViewInput::Visibility { visible } => {
                assert!(!visible);
                "visibility"
            }
            TerminalViewInput::Semantic { events } => {
                assert_eq!(events.len(), 7);
                assert!(matches!(&events[3], InputEvent::Text { text } if text == "你好"));
                assert!(matches!(&events[4], InputEvent::Paste { .. }));
                assert!(matches!(
                    &events[6],
                    InputEvent::Mouse(MouseEvent {
                        action: MouseAction::WheelUp,
                        lines: Some(3),
                        ..
                    })
                ));
                "semantic"
            }
            TerminalViewInput::Bytes { data } => {
                assert_eq!(data.0, b"ls -l\r\x1b[A");
                "bytes"
            }
            TerminalViewInput::Automatic { data } => {
                assert_eq!(data.0, b"\x1b[?62c\x1b[24;80R");
                "automatic"
            }
            TerminalViewInput::Unknown(_) => "unknown",
        });
        assert_eq!(kinds.last().copied(), Some(req.params.input.type_name()));
    }
    assert_eq!(
        kinds,
        [
            "focus",
            "resize",
            "theme",
            "semantic",
            "bytes",
            "automatic",
            "resize",
            "visibility"
        ]
    );
    let resp: Response<TerminalViewSendResult> = exact(&v["response"]);
    assert_eq!(resp.outcome.unwrap().state, SendState::Forwarded);
}

#[test]
fn terminal_view_events() {
    let v = fixture("messages/terminal_view_events.json");
    let ns: Vec<Notification<TerminalViewEventParams>> = v["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(exact)
        .collect();
    // 1: initial reset with membership and state.
    assert!(ns[0].params.reset);
    let TerminalViewEvent::View(view) = &ns[0].params.events[0] else {
        panic!()
    };
    assert_eq!(view.terminals.len(), 2);
    assert!(ns[0]
        .params
        .events
        .iter()
        .all(TerminalViewEvent::is_barrier));
    // 2: a full frame with facts.
    let TerminalViewEvent::Output(frame) = &ns[1].params.events[0] else {
        panic!()
    };
    assert_eq!(frame.kind, OutputKind::Full);
    assert_eq!(frame.data.0, b"\x1b[2J\x1b[1;1Hhi");
    assert_eq!(
        frame.cursor,
        Some(CursorFacts {
            x: 2,
            y: 0,
            visible: true
        })
    );
    // The facts a selection read needs: the content revision and the
    // screen-buffer row of the frame's first row.
    assert_eq!(frame.content_revision, Some(42));
    assert_eq!(frame.top_row, Some(118));
    assert!(ns[1].params.events[0].is_replaceable());
    assert!(!ns[1].params.events[1].is_barrier(), "input mode is state");
    // 3: ordered effects.
    assert!(
        matches!(&ns[2].params.events[0], TerminalViewEvent::Clipboard(c) if c.text == "copied text")
    );
    assert!(ns[2]
        .params
        .events
        .iter()
        .all(TerminalViewEvent::is_barrier));
    assert!(
        matches!(&ns[2].params.events[1], TerminalViewEvent::Optional(o) if o.kind == "bell" && o.count == Some(1))
    );
    // 4: reset with a new epoch.
    assert!(ns[3].params.reset);
    assert_ne!(ns[3].params.source_epoch, ns[2].params.source_epoch);
    assert!(
        matches!(&ns[3].params.events[0], TerminalViewEvent::State(StateEvent { connected: false, code: Some(c) }) if c == "native_disconnected")
    );
    // 5: a future event type is tolerated and kept raw; a missing kind is full.
    assert!(
        matches!(&ns[4].params.events[0], TerminalViewEvent::Unknown(raw) if raw["type"] == "output_patch")
    );
    assert!(ns[4].params.events[0].is_barrier());
    assert!(
        matches!(&ns[4].params.events[1], TerminalViewEvent::Output(o) if o.kind == OutputKind::Full)
    );
    // 6: stream append; an unknown output kind is neither full nor append.
    let TerminalViewEvent::Output(app) = &ns[5].params.events[0] else {
        panic!()
    };
    assert_eq!(app.kind, OutputKind::Append);
    assert!(app.cols.is_none());
    assert!(!ns[5].params.events[0].is_replaceable() && ns[5].params.events[0].is_barrier());
    assert!(
        matches!(&ns[5].params.events[1], TerminalViewEvent::Output(o) if o.kind == OutputKind::Unknown("scroll_hint".into()))
    );
    assert!(ns[5].params.events[1].is_barrier());
    // A stream size change: an append with the new size and no bytes, in
    // order with the terminal's other output.
    let TerminalViewEvent::Output(sized) = &ns[5].params.events[2] else {
        panic!()
    };
    assert_eq!(sized.kind, OutputKind::Append);
    assert_eq!((sized.cols, sized.rows), (Some(100), Some(28)));
    assert!(sized.data.0.is_empty());
    assert!(!ns[5].params.events[2].is_replaceable() && ns[5].params.events[2].is_barrier());
    // 7: fatal close with a reason.
    assert_eq!(ns[6].params.closed, Some(true));
    assert!(
        matches!(&ns[6].params.events[0], TerminalViewEvent::Error(e) if e.code.as_deref() == Some("event_overflow"))
    );
}

#[test]
fn known_request_dispatch_and_routing() {
    let cases = [
        ("docs/hello_request.json", None),
        ("docs/catalog_watch_request.json", Some("machine-1")),
        ("messages/catalog_get_request.json", Some("machine-1")),
        ("messages/command_submit_split.json", Some("machine-1")),
        ("messages/command_get_request.json", Some("machine-1")),
        ("messages/machines_watch_request.json", None),
    ];
    for (name, machine) in cases {
        let req: Request = serde_json::from_value(fixture(name)).unwrap();
        let k = KnownRequest::parse(&req).unwrap();
        assert!(!matches!(k, KnownRequest::Other { .. }), "{name}");
        assert_eq!(k.machine_id().map(|m| m.as_str()), machine, "{name}");
    }
    let open: Request =
        serde_json::from_value(fixture("messages/terminal_view_open.json")["request"].clone())
            .unwrap();
    assert_eq!(
        KnownRequest::parse(&open)
            .unwrap()
            .machine_id()
            .unwrap()
            .as_str(),
        "machine-1"
    );
    let other: Request = serde_json::from_value(json!({"jsonrpc":"2.0","id":"x","method":"conversation.watch","params":{"conversation_id":"c"}})).unwrap();
    assert!(matches!(
        KnownRequest::parse(&other).unwrap(),
        KnownRequest::Other { .. }
    ));
    // Known method with malformed params is an error.
    let bad: Request = serde_json::from_value(
        json!({"jsonrpc":"2.0","id":"x","method":"catalog.get","params":{}}),
    )
    .unwrap();
    assert!(KnownRequest::parse(&bad).is_err());
}
