mod common;

use common::fixture;
use serde_json::json;
use std::collections::BTreeSet;
use yahui_protocol::command::*;
use yahui_protocol::terminal::*;

#[test]
fn every_kind_input_and_result_roundtrips() {
    let cases = fixture("management_commands.json");
    let mut seen = BTreeSet::new();
    for case in cases.as_array().unwrap() {
        let kind = case["kind"].as_str().unwrap();
        let input = &case["input"];
        let cmd = ManagementCommand::parse(kind, input)
            .unwrap()
            .unwrap_or_else(|| panic!("{kind} not typed"));
        assert_eq!(cmd.kind().as_str(), kind);
        assert_eq!(&cmd.input(), input, "{kind} input re-encodes exactly");
        assert_eq!(
            ManagementCommand::parse(kind, &cmd.input())
                .unwrap()
                .unwrap(),
            cmd
        );

        let k = CommandKind::from(kind);
        let result = ManagementResult::parse(&k, &case["result"]).unwrap();
        assert_eq!(
            result.to_value(),
            case["result"],
            "{kind} result re-encodes exactly"
        );
        seen.insert(kind.to_owned());
    }
    let all: BTreeSet<String> = CommandKind::KNOWN
        .iter()
        .map(|k| k.as_str().to_owned())
        .collect();
    assert_eq!(seen, all, "fixture covers every command kind of 02.06");
}

#[test]
fn typed_variants_decode_as_expected() {
    let p = |k: &str, v| ManagementCommand::parse(k, &v).unwrap().unwrap();
    assert!(matches!(
        p(
            "pane.split",
            json!({"pane_id": "p", "direction": "down", "terminal": {"terminal_id": "t"}})
        ),
        ManagementCommand::PaneSplit(PaneSplit {
            terminal: SplitTerminal::Existing { .. },
            ..
        })
    ));
    assert!(matches!(
        p(
            "pane.split",
            json!({"pane_id": "p", "direction": "down", "terminal": {}})
        ),
        ManagementCommand::PaneSplit(PaneSplit {
            terminal: SplitTerminal::New {
                folder: None,
                argv: None
            },
            ..
        })
    ));
    assert!(matches!(
        p(
            "pane.move",
            json!({"pane_id": "p", "destination": {"new_tab_in": "w"}})
        ),
        ManagementCommand::PaneMove(PaneMove {
            destination: PaneDestination::NewTab { .. },
            ..
        })
    ));
    assert!(matches!(
        p(
            "pane.move",
            json!({"pane_id": "p", "destination": {"new_workspace": true}})
        ),
        ManagementCommand::PaneMove(PaneMove {
            destination: PaneDestination::NewWorkspace {
                new_workspace: true
            },
            ..
        })
    ));
    let ManagementCommand::WorktreeOpen(open) =
        p("worktree.open", json!({"workspace_id": "w", "path": "/x"}))
    else {
        panic!()
    };
    assert!(open.is_valid());
    let ManagementCommand::WorktreeOpen(open) = p(
        "worktree.open",
        json!({"workspace_id": "w", "path": "/x", "branch": "b"}),
    ) else {
        panic!()
    };
    assert!(!open.is_valid());
    // Unknown open-vocabulary words decode and are kept.
    let ManagementCommand::PaneSplit(s) = p(
        "pane.split",
        json!({"pane_id": "p", "direction": "diagonal", "terminal": {}}),
    ) else {
        panic!()
    };
    assert_eq!(s.direction, PaneDirection::Unknown("diagonal".into()));
    let ManagementCommand::PaneMove(PaneMove {
        destination: PaneDestination::Tab { direction, .. },
        ..
    }) = p(
        "pane.move",
        json!({"pane_id": "p", "destination": {"tab_id": "t", "beside_pane_id": "q", "direction": "up"}}),
    )
    else {
        panic!()
    };
    assert_eq!(direction, Some(PaneDirection::Up));
    // Unknown input fields are ignored.
    assert!(matches!(
        p(
            "terminal.end",
            json!({"terminal_id": "t", "signal": "TERM"})
        ),
        ManagementCommand::TerminalEnd(_)
    ));
}

#[test]
fn malformed_inputs_and_foreign_kinds() {
    assert!(ManagementCommand::parse("workspace.rename", &json!({"label": "x"})).is_err());
    assert!(ManagementCommand::parse("pane.close", &json!({"pane_id": "p"})).is_err());
    assert!(
        ManagementCommand::parse("prompt.submit", &json!({"text": "hi"}))
            .unwrap()
            .is_none()
    );
    assert!(ManagementCommand::parse("future.kind", &json!({}))
        .unwrap()
        .is_none());
}

#[test]
fn submission_requires_runtime_and_epoch() {
    let base = json!({"machine_id": "m", "command_id": "c", "kind": "terminal.end", "target": {"runtime_id": "r"},
                      "preconditions": {"runtime_epoch": "e"}, "input": {"terminal_id": "t"}});
    let ok: CommandSubmitParams = serde_json::from_value(base.clone()).unwrap();
    let sub = ok.management().unwrap().unwrap();
    assert_eq!(sub.to_params(), ok);

    let mut no_rt = base.clone();
    no_rt["target"] = json!({});
    let p: CommandSubmitParams = serde_json::from_value(no_rt).unwrap();
    assert!(matches!(
        p.management(),
        Err(ManagementParseError::MissingRuntime)
    ));

    let mut no_epoch = base.clone();
    no_epoch["preconditions"] = json!({});
    let p: CommandSubmitParams = serde_json::from_value(no_epoch).unwrap();
    assert!(matches!(
        p.management(),
        Err(ManagementParseError::MissingEpoch)
    ));
}

#[test]
fn capability_check() {
    // Herdr-like runtime: no keep, no unplaced terminals.
    let herdr = [
        "workspace.close",
        "tab.close",
        "pane.close",
        "terminal.create",
        "pane.split",
    ];
    // herdr-core-like runtime: options listed.
    let core = [
        "pane.close",
        "pane.close:keep",
        "terminal.create",
        "terminal.create:unplaced",
        "terminal.unplace",
    ];
    let p = |k: &str, v| ManagementCommand::parse(k, &v).unwrap().unwrap();

    let close_end = p("pane.close", json!({"pane_id": "p", "terminal": "end"}));
    let close_keep = p("pane.close", json!({"pane_id": "p", "terminal": "keep"}));
    assert!(close_end.supported_by(&herdr));
    assert!(!close_keep.supported_by(&herdr));
    assert!(close_keep.supported_by(&core));
    assert_eq!(
        close_keep.required_capabilities(),
        ["pane.close:keep", "pane.close"]
    );

    let placed = p(
        "terminal.create",
        json!({"placement": {"workspace_id": "w"}}),
    );
    let unplaced = p("terminal.create", json!({}));
    assert!(placed.supported_by(&herdr));
    assert!(!unplaced.supported_by(&herdr));
    assert!(unplaced.supported_by(&core));

    let ws_keep = p(
        "workspace.close",
        json!({"workspace_id": "w", "terminals": "keep"}),
    );
    assert!(!ws_keep.supported_by(&herdr));
    assert!(ws_keep.supported_by(&["workspace.close", "workspace.close:keep"]));
    // An option entry alone does not enable the kind.
    assert!(!close_keep.supported_by(&["pane.close:keep"]));

    let unplace = p("terminal.unplace", json!({"terminal_id": "t"}));
    assert!(!unplace.supported_by(&herdr));
    assert!(unplace.supported_by(&core));

    assert_eq!(
        split_capability("pane.close:keep"),
        ("pane.close", Some("keep"))
    );
    assert_eq!(split_capability("pane.split"), ("pane.split", None));
}

#[test]
fn split_with_existing_terminal_needs_option() {
    let p = |v| ManagementCommand::parse("pane.split", &v).unwrap().unwrap();
    let new = p(json!({"pane_id": "p", "direction": "right", "terminal": {"folder": "/tmp"}}));
    let existing =
        p(json!({"pane_id": "p", "direction": "down", "terminal": {"terminal_id": "t"}}));
    assert_eq!(new.required_option(), None);
    assert_eq!(existing.required_option(), Some("existing"));
    assert_eq!(
        existing.required_capabilities(),
        ["pane.split:existing", "pane.split"]
    );
    assert!(new.supported_by(&["pane.split"]));
    assert!(!existing.supported_by(&["pane.split"]));
    assert!(existing.supported_by(&["pane.split", "pane.split:existing"]));
    assert!(!existing.supported_by(&["pane.split:existing"]));
}

#[test]
fn mute_commands_name_their_object_and_need_their_own_capability() {
    let p = |k: &str, v| ManagementCommand::parse(k, &v).unwrap().unwrap();

    let tab = p("tab.mute", json!({"tab_id": "tab-2", "muted": true}));
    assert_eq!(
        tab,
        ManagementCommand::TabMute(TabMute {
            tab_id: "tab-2".into(),
            muted: true
        })
    );
    assert_eq!(tab.kind(), CommandKind::TabMute);
    assert_eq!(
        tab.target(),
        CommandTarget {
            tab_id: Some("tab-2".into()),
            ..Default::default()
        }
    );
    assert_eq!(tab.required_capabilities(), ["tab.mute"]);
    assert!(!tab.supported_by(&["tab.rename", "terminal.mute"]));

    let term = p(
        "terminal.mute",
        json!({"terminal_id": "term-3", "muted": false}),
    );
    assert_eq!(
        term,
        ManagementCommand::TerminalMute(TerminalMute {
            terminal_id: "term-3".into(),
            muted: false
        })
    );
    assert_eq!(term.kind(), CommandKind::TerminalMute);
    assert_eq!(
        term.target(),
        CommandTarget {
            terminal_id: Some("term-3".into()),
            ..Default::default()
        }
    );
    assert_eq!(term.required_capabilities(), ["terminal.mute"]);
    assert!(term.supported_by(&["terminal.mute"]));

    // `muted` says which way: it has no default.
    assert!(ManagementCommand::parse("tab.mute", &json!({"tab_id": "tab-2"})).is_err());
    assert!(ManagementCommand::parse("terminal.mute", &json!({"terminal_id": "term-3"})).is_err());
    // Both answer with no fields.
    for kind in [CommandKind::TabMute, CommandKind::TerminalMute] {
        assert_eq!(
            ManagementResult::parse(&kind, &json!({})).unwrap(),
            ManagementResult::Empty
        );
    }
}

#[test]
fn result_of_empty_kinds_accepts_null_or_object() {
    for v in [json!(null), json!({}), json!({"future": 1})] {
        assert_eq!(
            ManagementResult::parse(&CommandKind::TabRename, &v).unwrap(),
            ManagementResult::Empty
        );
    }
    assert!(ManagementResult::parse(&CommandKind::TerminalCreate, &json!({})).is_err());
}

#[test]
fn semantic_input_validation() {
    let ev = |v| serde_json::from_value::<InputEvent>(v).unwrap();
    let key = ev(json!({"kind": "key", "key": "a", "modifiers": 0}));
    let batch = |events: Vec<InputEvent>| TerminalViewInput::Semantic { events };

    assert!(batch(vec![key.clone()]).validate().is_ok());
    assert_eq!(batch(vec![]).validate(), Err(InputError::BatchSize(0)));
    assert!(batch(vec![key.clone(); 64]).validate().is_ok());
    assert_eq!(
        batch(vec![key.clone(); 65]).validate(),
        Err(InputError::BatchSize(65))
    );

    // A malformed tail rejects the whole batch.
    let bad_mods = ev(json!({"kind": "key", "key": "a", "modifiers": 64}));
    assert!(matches!(
        batch(vec![key.clone(), bad_mods]).validate(),
        Err(InputError::Event { index: 1, .. })
    ));
    let unknown = ev(json!({"kind": "gesture", "scale": 2}));
    assert!(matches!(unknown, InputEvent::Unknown(_)));
    assert!(matches!(
        batch(vec![key.clone(), unknown]).validate(),
        Err(InputError::Event { index: 1, .. })
    ));
    let bad_button = ev(
        json!({"kind": "mouse", "action": "down", "button": 3, "column": 0, "row": 0, "modifiers": 0}),
    );
    assert!(batch(vec![bad_button]).validate().is_err());
    let bad_phase = ev(json!({"kind": "key", "key": "a", "modifiers": 0, "phase": "hold"}));
    assert!(batch(vec![bad_phase]).validate().is_err());
    let empty_phase = ev(json!({"kind": "key", "key": "a", "modifiers": 0, "phase": ""}));
    assert!(batch(vec![empty_phase]).validate().is_ok());

    let unknown_input: TerminalViewInput =
        serde_json::from_value(json!({"type": "scroll_region", "rows": 3})).unwrap();
    assert_eq!(unknown_input.validate(), Err(InputError::UnsupportedInput));
    // The legacy singular `event` field is not the canonical shape.
    assert!(serde_json::from_value::<TerminalViewInput>(
        json!({"type": "semantic", "event": {"kind": "text", "text": "x"}})
    )
    .is_err());
}

#[test]
fn stream_input_and_mode_rules() {
    let bytes = |n: usize| TerminalViewInput::Bytes {
        data: Base64Bytes(vec![b'x'; n]),
    };
    let auto = TerminalViewInput::Automatic {
        data: Base64Bytes(b"\x1b[0n".to_vec()),
    };
    assert!(bytes(1).validate().is_ok());
    assert!(bytes(MAX_INPUT_BYTES).validate().is_ok());
    assert_eq!(bytes(0).validate(), Err(InputError::ByteCount(0)));
    assert_eq!(
        bytes(MAX_INPUT_BYTES + 1).validate(),
        Err(InputError::ByteCount(MAX_INPUT_BYTES + 1))
    );
    // Invalid base64 does not decode.
    assert!(
        serde_json::from_value::<TerminalViewInput>(json!({"type": "bytes", "data": "%%%"}))
            .is_err()
    );

    let semantic = TerminalViewInput::Semantic {
        events: vec![InputEvent::Text { text: "a".into() }],
    };
    let focus = TerminalViewInput::Focus { focused: true };
    let resize = TerminalViewInput::Resize { cols: 80, rows: 24 };
    for (input, rendered, stream) in [
        (&semantic, true, false),
        (&bytes(3), false, true),
        (&auto, false, true),
        (&focus, true, true),
        (&resize, true, true),
    ] {
        assert_eq!(
            input.validate_for(&ViewMode::Rendered).is_ok(),
            rendered,
            "{input:?}"
        );
        assert_eq!(
            input.validate_for(&ViewMode::Stream).is_ok(),
            stream,
            "{input:?}"
        );
    }
    assert!(matches!(
        semantic.validate_for(&ViewMode::Stream),
        Err(InputError::WrongMode {
            input: "semantic",
            mode: "stream"
        })
    ));
    // Only view-wide inputs in an unknown mode.
    assert!(focus.validate_for(&ViewMode::Unknown("x".into())).is_ok());
    assert!(semantic
        .validate_for(&ViewMode::Unknown("x".into()))
        .is_err());
    // Resize geometry bounds.
    assert_eq!(
        TerminalViewInput::Resize { cols: 1, rows: 24 }.validate(),
        Err(InputError::Geometry)
    );
    assert_eq!(
        TerminalViewInput::Resize {
            cols: 80,
            rows: 301
        }
        .validate(),
        Err(InputError::Geometry)
    );
    assert!(semantic.targets_terminal() && auto.targets_terminal());
    assert!(!focus.targets_terminal() && !resize.targets_terminal());
}
