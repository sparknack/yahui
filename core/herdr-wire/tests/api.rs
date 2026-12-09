//! Herdr JSON API types (src/api/schema*.rs) compiled from upstream.

use std::collections::HashMap;

use herdr_wire::api::schema::*;
use serde_json::{json, Value};

/// JSON produced by the upstream types parses back into the same value, and
/// its serialized form is stable.
fn round_trip<T>(value: &T) -> Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let text = serde_json::to_string(value).unwrap();
    let parsed: T = serde_json::from_str(&text).unwrap();
    assert_eq!(&parsed, value);
    serde_json::from_str(&text).unwrap()
}

fn workspace() -> WorkspaceInfo {
    WorkspaceInfo {
        workspace_id: "w_1".into(),
        number: 1,
        label: "yahui".into(),
        focused: true,
        pane_count: 2,
        tab_count: 1,
        active_tab_id: "w_1:t_1".into(),
        agent_status: AgentStatus::Working,
        tokens: HashMap::new(),
        worktree: Some(WorkspaceWorktreeInfo {
            repo_key: "github.com/x/yahui".into(),
            repo_name: "yahui".into(),
            repo_root: "/src/yahui".into(),
            checkout_path: "/src/yahui".into(),
            is_linked_worktree: false,
        }),
    }
}

fn tab() -> TabInfo {
    TabInfo {
        tab_id: "w_1:t_1".into(),
        workspace_id: "w_1".into(),
        number: 1,
        label: "1".into(),
        focused: true,
        pane_count: 2,
        agent_status: AgentStatus::Idle,
    }
}

fn pane(id: &str, focused: bool) -> PaneInfo {
    PaneInfo {
        pane_id: id.into(),
        terminal_id: format!("term-{id}"),
        workspace_id: "w_1".into(),
        tab_id: "w_1:t_1".into(),
        focused,
        cwd: Some("/src/yahui".into()),
        foreground_cwd: None,
        restore_error: None,
        label: None,
        agent: Some("claude".into()),
        title: None,
        terminal_title: Some("claude".into()),
        terminal_title_stripped: None,
        display_agent: None,
        agent_status: AgentStatus::Blocked,
        state_labels: HashMap::from([("reason".to_string(), "permission".to_string())]),
        tokens: HashMap::new(),
        agent_session: None,
        scroll: None,
        revision: 7,
    }
}

fn rect(x: u16, width: u16) -> PaneLayoutRect {
    PaneLayoutRect {
        x,
        y: 0,
        width,
        height: 40,
    }
}

#[test]
fn session_snapshot_request_and_response() {
    let request = Request {
        id: "1".into(),
        method: Method::SessionSnapshot(EmptyParams {}),
    };
    assert_eq!(
        round_trip(&request),
        json!({"id": "1", "method": "session.snapshot", "params": {}})
    );

    let snapshot = SessionSnapshot {
        version: "0.9.5".into(),
        protocol: 22,
        focused_workspace_id: Some("w_1".into()),
        focused_tab_id: Some("w_1:t_1".into()),
        focused_pane_id: Some("p_1".into()),
        workspaces: vec![workspace()],
        tabs: vec![tab()],
        panes: vec![pane("p_1", true), pane("p_2", false)],
        layouts: vec![PaneLayoutSnapshot {
            workspace_id: "w_1".into(),
            tab_id: "w_1:t_1".into(),
            zoomed: false,
            area: rect(0, 160),
            focused_pane_id: "p_1".into(),
            panes: vec![
                PaneLayoutPane {
                    pane_id: "p_1".into(),
                    focused: true,
                    rect: rect(0, 80),
                },
                PaneLayoutPane {
                    pane_id: "p_2".into(),
                    focused: false,
                    rect: rect(80, 80),
                },
            ],
            splits: vec![PaneLayoutSplit {
                id: "root".into(),
                direction: SplitDirection::Right,
                ratio: 0.5,
                rect: rect(0, 160),
            }],
        }],
        agents: vec![],
    };
    let response = SuccessResponse {
        id: "1".into(),
        result: ResponseResult::SessionSnapshot {
            snapshot: Box::new(snapshot),
        },
    };
    let value = round_trip(&response);
    assert_eq!(value["result"]["type"], "session_snapshot");
    assert_eq!(value["result"]["snapshot"]["workspaces"][0]["agent_status"], "working");
    assert_eq!(value["result"]["snapshot"]["panes"][0]["state_labels"]["reason"], "permission");
    assert_eq!(value["result"]["snapshot"]["layouts"][0]["splits"][0]["direction"], "right");
}

#[test]
fn layout_export_request_and_response() {
    let request = Request {
        id: "2".into(),
        method: Method::LayoutExport(LayoutExportParams {
            tab_id: Some("w_1:t_1".into()),
            pane_id: None,
        }),
    };
    assert_eq!(
        round_trip(&request),
        json!({"id": "2", "method": "layout.export", "params": {"tab_id": "w_1:t_1"}})
    );

    let layout = LayoutDescription {
        workspace_id: "w_1".into(),
        tab_id: "w_1:t_1".into(),
        zoomed: false,
        focused_pane_id: "p_1".into(),
        root: LayoutNode::Split {
            direction: SplitDirection::Down,
            ratio: 0.25,
            first: Box::new(LayoutNode::Pane {
                pane: LayoutPane {
                    pane_id: Some("p_1".into()),
                    label: Some("editor".into()),
                    cwd: Some("/src".into()),
                    command: None,
                    env: HashMap::new(),
                },
            }),
            second: Box::new(LayoutNode::Pane {
                pane: LayoutPane {
                    pane_id: Some("p_2".into()),
                    ..LayoutPane::default()
                },
            }),
        },
    };
    let response = SuccessResponse {
        id: "2".into(),
        result: ResponseResult::LayoutExport {
            layout: layout.clone(),
        },
    };
    let value = round_trip(&response);
    // The pane node is flattened into the tagged node object.
    assert_eq!(
        value["result"]["layout"]["root"],
        json!({
            "type": "split", "direction": "down", "ratio": 0.25,
            "first": {"type": "pane", "pane_id": "p_1", "label": "editor", "cwd": "/src"},
            "second": {"type": "pane", "pane_id": "p_2"}
        })
    );
}

#[test]
fn events_subscribe_and_event_envelopes() {
    let request = Request {
        id: "3".into(),
        method: Method::EventsSubscribe(EventsSubscribeParams {
            subscriptions: vec![
                Subscription::WorkspaceCreated {},
                Subscription::PaneClosed {},
                Subscription::LayoutUpdated {},
                Subscription::PaneAgentStatusChanged {
                    pane_id: "p_1".into(),
                    agent_status: None,
                },
            ],
        }),
    };
    assert_eq!(
        round_trip(&request)["params"]["subscriptions"],
        json!([
            {"type": "workspace.created"},
            {"type": "pane.closed"},
            {"type": "layout.updated"},
            {"type": "pane.agent_status_changed", "pane_id": "p_1"}
        ])
    );
    let ack = SuccessResponse {
        id: "3".into(),
        result: ResponseResult::SubscriptionStarted {},
    };
    assert_eq!(round_trip(&ack), json!({"id": "3", "result": {"type": "subscription_started"}}));

    let events = [
        EventEnvelope {
            event: EventKind::WorkspaceCreated,
            data: EventData::WorkspaceCreated {
                workspace: workspace(),
            },
        },
        EventEnvelope {
            event: EventKind::WorkspaceRenamed,
            data: EventData::WorkspaceRenamed {
                workspace_id: "w_1".into(),
                label: "renamed".into(),
            },
        },
        EventEnvelope {
            event: EventKind::WorkspaceClosed,
            data: EventData::WorkspaceClosed {
                workspace_id: "w_1".into(),
                workspace: None,
            },
        },
    ];
    for event in &events {
        round_trip(event);
    }
    assert_eq!(
        round_trip(&events[1]),
        json!({"event": "workspace_renamed",
               "data": {"type": "workspace_renamed", "workspace_id": "w_1", "label": "renamed"}})
    );

    let status = SubscriptionEventEnvelope {
        event: SubscriptionEventKind::PaneAgentStatusChanged,
        data: SubscriptionEventData::PaneAgentStatusChanged(PaneAgentStatusChangedEvent {
            pane_id: "p_1".into(),
            workspace_id: "w_1".into(),
            agent_status: AgentStatus::Done,
            agent: Some("codex".into()),
            title: None,
            display_agent: None,
            state_labels: HashMap::new(),
        }),
    };
    assert_eq!(round_trip(&status)["event"], "pane.agent_status_changed");
}

#[test]
fn management_requests_use_upstream_method_names() {
    let cases = [
        (
            Method::WorkspaceCreate(WorkspaceCreateParams {
                source_workspace_id: None,
                cwd: Some("/src".into()),
                focus: false,
                label: Some("new".into()),
                env: HashMap::new(),
            }),
            "workspace.create",
        ),
        (
            Method::WorkspaceRename(WorkspaceRenameParams {
                workspace_id: "w_1".into(),
                label: "x".into(),
            }),
            "workspace.rename",
        ),
        (
            Method::WorkspaceClose(WorkspaceCloseParams {
                workspace_id: "w_1".into(),
                close_group: false,
            }),
            "workspace.close",
        ),
        (
            Method::TabRename(TabRenameParams {
                tab_id: "w_1:t_1".into(),
                label: "logs".into(),
            }),
            "tab.rename",
        ),
        (
            Method::PaneSplit(PaneSplitParams {
                workspace_id: None,
                target_pane_id: Some("p_1".into()),
                direction: SplitDirection::Right,
                ratio: Some(0.5),
                cwd: None,
                focus: true,
                right_click: Default::default(),
                env: HashMap::new(),
            }),
            "pane.split",
        ),
        (
            Method::PaneClose(PaneTarget {
                pane_id: "p_2".into(),
            }),
            "pane.close",
        ),
        (
            Method::LayoutSetSplitRatio(LayoutSetSplitRatioParams {
                tab_id: Some("w_1:t_1".into()),
                pane_id: None,
                path: vec![],
                ratio: 0.3,
            }),
            "layout.set_split_ratio",
        ),
    ];
    for (method, name) in cases {
        let request = Request {
            id: "m".into(),
            method,
        };
        assert_eq!(round_trip(&request)["method"], name);
    }

    // Errors and unknown methods.
    let error: ErrorResponse = serde_json::from_value(
        json!({"id": "9", "error": {"code": "not_found", "message": "no pane"}}),
    )
    .unwrap();
    assert_eq!(error.error.code, "not_found");
    assert!(serde_json::from_value::<Request>(json!({"id": "x", "method": "no.such", "params": {}}))
        .is_err());
}

/// The strongest check that the types compiled here are herdr's API: the
/// JSON Schema they generate equals the schema artifact herdr commits
/// (`docs/next/api/herdr-api.schema.json`, checked by upstream's own
/// `generated_protocol_schema_artifact_is_current` test). This also covers
/// the shimmed enums that appear in the API.
#[test]
fn generated_schema_equals_upstream_artifact() {
    fn entry<T: schemars::JsonSchema>(name: &str) -> Value {
        let mut schema = serde_json::to_value(schemars::schema_for!(T)).unwrap();
        rewrite_refs(&mut schema, name);
        schema
    }
    // Same as upstream src/api/schema/tests.rs `rewrite_schema_refs`.
    fn rewrite_refs(value: &mut Value, name: &str) {
        match value {
            Value::Object(object) => {
                if let Some(Value::String(reference)) = object.get_mut("$ref") {
                    if let Some(path) = reference.strip_prefix("#/") {
                        *reference = format!("#/schemas/{name}/{path}");
                    }
                }
                for child in object.values_mut() {
                    rewrite_refs(child, name);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| rewrite_refs(item, name)),
            _ => {}
        }
    }
    let actual = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Herdr API",
        "schema_version": 1,
        "protocol": herdr_wire::PROTOCOL_VERSION,
        "schemas": {
            "request": entry::<Request>("request"),
            "success_response": entry::<SuccessResponse>("success_response"),
            "error_response": entry::<ErrorResponse>("error_response"),
            "event": entry::<EventEnvelope>("event"),
            "subscription_event": entry::<SubscriptionEventEnvelope>("subscription_event"),
        },
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/upstream/herdr/docs/next/api/herdr-api.schema.json"
    );
    let expected = std::fs::read_to_string(path).unwrap();
    assert_eq!(
        format!("{}\n", serde_json::to_string_pretty(&actual).unwrap()),
        expected
    );
}
