//! hc-client: generated types, upstream framing, and the connection logic
//! against an in-process fake core.

use std::collections::HashMap;

use hc_client::events::{EventData, Notification};
use hc_client::types::{self, methods};
use hc_client::{Client, Error, wire};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

fn terminal_json(address: &str) -> Value {
    // Required fields of `Terminal` in hc.openrpc.json, plus the optional
    // ones a source reads (labels, parent, status, foreground).
    json!({
        "address": address,
        "labels": {"herdr.space": "s1", "herdr.tab": "s1t1"},
        "argv": ["claude"],
        "cwd": "/src/yahui",
        "state": "live",
        "created_ms": 1_760_000_000_000u64,
        "screen": "main",
        "cols": 120,
        "rows": 40,
        "pid": 4242,
        "parent": "t3",
        "name": "agent",
        "title": "claude: refactor",
        "status": {"state": "blocked", "kind": "permission", "app": "claude", "msg": "", "title": ""},
        "foreground": {"pid": 4242, "name": "node", "argv": ["node", "claude"], "cwd": "/src/yahui"},
        "a_field_from_a_newer_core": {"ignored": true}
    })
}

#[test]
fn terminal_list_result_parses() {
    // The reply shape from schema/README.md ("Connecting").
    let reply = json!({"terminals": [terminal_json("t7"), terminal_json("rohan/t2")],
                       "hidden_finished": 0, "machines": []});
    let list: types::ListResult = serde_json::from_value(reply).unwrap();
    assert_eq!(list.terminals.len(), 2);
    let t = &list.terminals[0];
    assert_eq!(t.address, "t7");
    assert_eq!(t.labels["herdr.space"], "s1");
    assert_eq!(t.parent.as_deref(), Some("t3"));
    assert_eq!(t.status.as_ref().unwrap().state, "blocked");
    assert_eq!(t.status.as_ref().unwrap().kind.as_deref(), Some("permission"));
    assert_eq!(t.foreground.as_ref().unwrap().name, "node");
    assert!(!t.keep, "optional booleans default as the schema says");

    // Missing required fields are rejected.
    let mut broken = terminal_json("t8");
    broken.as_object_mut().unwrap().remove("cwd");
    assert!(serde_json::from_value::<types::Terminal>(broken).is_err());
}

#[test]
fn params_serialize_like_the_schema() {
    let list = types::TerminalListParams {
        all: false,
        labels: HashMap::from([("herdr.space".into(), "s1".into())]),
    };
    assert_eq!(serde_json::to_value(&list).unwrap(), json!({"all": false, "labels": {"herdr.space": "s1"}}));

    let subscribe = types::EventsSubscribeParams {
        children_of: None,
        docs: vec!["herdr-app".into()],
        labels: HashMap::new(),
        terminal: None,
    };
    assert_eq!(serde_json::to_value(&subscribe).unwrap(), json!({"docs": ["herdr-app"]}));

    let set = types::DocSetParams {
        name: "herdr-app".into(),
        on: None,
        value: json!({"spaces": []}),
        version: 3,
    };
    assert_eq!(
        serde_json::to_value(&set).unwrap(),
        json!({"name": "herdr-app", "value": {"spaces": []}, "version": 3})
    );
}

#[test]
fn every_method_has_a_marker() {
    assert_eq!(types::METHOD_NAMES.len(), 36);
    for name in ["hello", "terminal.list", "terminal.attach", "events.subscribe", "doc.get", "doc.set"] {
        assert!(types::METHOD_NAMES.contains(&name), "{name}");
    }
    fn name<M: hc_client::Method>() -> &'static str {
        M::NAME
    }
    assert_eq!(name::<methods::TerminalList>(), "terminal.list");
    assert_eq!(name::<methods::EventsSubscribe>(), "events.subscribe");
    assert_eq!(name::<methods::DocSet>(), "doc.set");
}

#[test]
fn subscribe_snapshot_and_notifications_parse() {
    let snapshot: types::SubscribeResult =
        serde_json::from_value(json!({"seq": 41, "terminals": [terminal_json("t7")], "channel": null})).unwrap();
    assert_eq!(snapshot.seq, 41);
    assert_eq!(snapshot.terminals[0].address, "t7");

    // Shapes from schema/README.md ("Events" and "Documents").
    let lines = [
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":42,"type":"created","terminal":"t9","data": terminal_json("t9")}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":43,"type":"status","terminal":"t7",
               "data":{"status":{"state":"working","app":"claude","msg":"","title":""},"records":{},"reported":true}}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":44,"type":"lost","terminal":"t7",
               "data":{"reason":"signaled","exit_code":null,"signal":9,"finished_ms":null}}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":45,"type":"foreground","terminal":"t7","data":null}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":46,"type":"doc","data":{"name":"herdr-app","version":2}}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":47,"type":"labels","terminal":"t7","machine":"rohan",
               "data":{"labels":{"herdr.space":"s2"}}}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":48,"type":"removed","terminal":"t7","data":{}}}),
        json!({"jsonrpc":"2.0","method":"event","params":{"seq":49,"type":"something_new","terminal":"t7","data":{"x":1}}}),
        json!({"jsonrpc":"2.0","method":"heartbeat","params":{"seq":49}}),
        json!({"jsonrpc":"2.0","method":"missed","params":{"seq":57,"terminals":[terminal_json("t7")]}}),
    ];
    let parsed: Vec<Notification> = lines
        .iter()
        .map(|line| serde_json::from_value(line.clone()).unwrap_or_else(|e| panic!("{line}: {e}")))
        .collect();

    let Notification::Event(created) = &parsed[0] else { panic!() };
    assert_eq!((created.seq, created.terminal.as_deref()), (42, Some("t9")));
    assert!(matches!(&created.data, EventData::Created(t) if t.address == "t9"));
    let Notification::Event(status) = &parsed[1] else { panic!() };
    assert!(matches!(&status.data, EventData::Status { status: Some(s), reported: true, .. } if s.state == "working"));
    let Notification::Event(lost) = &parsed[2] else { panic!() };
    assert!(matches!(&lost.data, EventData::Lost(e) if e.signal == Some(9) && e.exit_code.is_none()));
    let Notification::Event(fg) = &parsed[3] else { panic!() };
    assert!(matches!(&fg.data, EventData::Foreground(None)));
    let Notification::Event(doc) = &parsed[4] else { panic!() };
    assert!(doc.terminal.is_none());
    assert!(matches!(&doc.data, EventData::Doc { name, version: 2 } if name == "herdr-app"));
    let Notification::Event(labels) = &parsed[5] else { panic!() };
    assert_eq!(labels.machine.as_deref(), Some("rohan"));
    let Notification::Event(removed) = &parsed[6] else { panic!() };
    assert!(matches!(&removed.data, EventData::Removed {}));
    let Notification::Event(unknown) = &parsed[7] else { panic!() };
    assert!(matches!(&unknown.data, EventData::Other(v) if v["type"] == "something_new"));
    assert!(matches!(parsed[8], Notification::Heartbeat { seq: 49 }));
    assert!(matches!(&parsed[9], Notification::Missed { seq: 57, terminals } if terminals.len() == 1));
}

#[test]
fn framed_mode_frame_layout() {
    // [channel u32 LE][kind u8][len u32 LE][payload], encoded by herdr-core's own wire.rs.
    let frame = wire::encode(0x0102_0304, wire::RESIZE, &[80, 0, 24, 0]);
    assert_eq!(frame, [4, 3, 2, 1, 3, 4, 0, 0, 0, 80, 0, 24, 0]);
    let header: [u8; wire::HEADER] = frame[..wire::HEADER].try_into().unwrap();
    assert_eq!(wire::decode_header(&header).unwrap(), (0x0102_0304, wire::RESIZE, 4));

    let mut oversized = header;
    oversized[5..9].copy_from_slice(&((wire::MAX_PAYLOAD as u32) + 1).to_le_bytes());
    assert!(wire::decode_header(&oversized).is_err());

    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    rt.block_on(async {
        let mut bytes = wire::encode(0, wire::DATA, br#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        bytes.extend(wire::encode(5, wire::CLOSE, br#"{"reason":"exited","exit_code":0,"signal":null}"#));
        let mut reader = &bytes[..];
        let (channel, kind, payload) = wire::read_frame(&mut reader).await.unwrap().unwrap();
        assert_eq!((channel, kind), (0, wire::DATA));
        assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap()["id"], 1);
        let (channel, kind, payload) = wire::read_frame(&mut reader).await.unwrap().unwrap();
        assert_eq!((channel, kind), (5, wire::CLOSE));
        assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap()["reason"], "exited");
        assert!(wire::read_frame(&mut reader).await.unwrap().is_none(), "clean end between frames");
    });
}

#[tokio::test]
async fn plain_mode_calls_errors_and_notifications() {
    let (client_side, core_side) = tokio::io::duplex(1 << 16);
    let (cr, cw) = tokio::io::split(client_side);
    let mut client = Client::plain(cr, cw);

    let (sr, mut sw) = tokio::io::split(core_side);
    let core = tokio::spawn(async move {
        let mut lines = BufReader::new(sr).lines();
        // terminal.list
        let request: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(request["method"], "terminal.list");
        assert_eq!(request["params"]["labels"]["herdr.space"], "s1");
        let reply = json!({"jsonrpc":"2.0","id":request["id"],
                           "result":{"terminals":[terminal_json("t7")],"hidden_finished":0,"machines":[]}});
        sw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        // terminal.get on a missing terminal: an error with a stable kind.
        let request: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        let reply = json!({"jsonrpc":"2.0","id":request["id"],
                           "error":{"code":-32000,"message":"no terminal t9","data":{"kind":"not_found","hint":"hc ls"}}});
        sw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        // events.subscribe, then notifications.
        let request: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(request["method"], "events.subscribe");
        let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":{"seq":1,"terminals":[]}});
        sw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        let note = json!({"jsonrpc":"2.0","method":"event","params":{"seq":2,"type":"title","terminal":"t7","data":{"title":"vim"}}});
        sw.write_all(format!("{note}\n").as_bytes()).await.unwrap();
    });

    let params = types::TerminalListParams {
        all: false,
        labels: HashMap::from([("herdr.space".into(), "s1".into())]),
    };
    let list = client.call::<methods::TerminalList>(&params).await.unwrap();
    assert_eq!(list.terminals[0].address, "t7");

    let get = types::TerminalGetParams {
        terminal: "t9".into(),
        ..serde_json::from_value(json!({"terminal": "t9"})).unwrap()
    };
    match client.call::<methods::TerminalGet>(&get).await {
        Err(Error::Rpc(e)) => assert_eq!((e.kind.as_str(), e.code), ("not_found", -32000)),
        other => panic!("{other:?}"),
    }

    let subscribe = types::EventsSubscribeParams {
        children_of: None,
        docs: vec![],
        labels: HashMap::new(),
        terminal: None,
    };
    let snapshot = client.call::<methods::EventsSubscribe>(&subscribe).await.unwrap();
    assert_eq!(snapshot.seq, 1);
    let Some(Notification::Event(event)) = client.notification().await else { panic!() };
    assert!(matches!(event.data, EventData::Title { title } if title == "vim"));
    core.await.unwrap();
}

#[tokio::test]
async fn framed_mode_hello_rpc_and_attach_stream() {
    let (client_side, core_side) = tokio::io::duplex(1 << 16);
    let (cr, cw) = tokio::io::split(client_side);
    let (sr, mut sw) = tokio::io::split(core_side);

    let core = tokio::spawn(async move {
        let mut reader = BufReader::new(sr);
        // hello arrives as a plain line; the reply is the last plain line.
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let hello: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(hello["method"], "hello");
        assert_eq!(hello["params"]["framed"], true);
        let reply = json!({"jsonrpc":"2.0","id":hello["id"],"result":{
            "generation":1,"version":"0.1.21","framed":true,"methods":["terminal.attach"],
            "features":["automatic_input","resize_notifications"],
            "core":{"id":"c1","name":"box","version":"0.1.21"}}});
        sw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();

        // terminal.attach on channel 0; reply, then stream frames at once.
        let (channel, kind, payload) = wire::read_frame(&mut reader).await.unwrap().unwrap();
        assert_eq!((channel, kind), (0, wire::DATA));
        let request: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(request["method"], "terminal.attach");
        let result = json!({"channel": 5, "terminal": terminal_json("t7"),
                            "resize_notifications": false, "automatic_input": true});
        let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        let mut out = wire::encode(0, wire::DATA, &serde_json::to_vec(&reply).unwrap());
        out.extend(wire::encode(5, wire::DATA, b"\x1b[2J$ "));
        out.extend(wire::encode(5, wire::DATA, b"ls\r\n"));
        sw.write_all(&out).await.unwrap();

        // The viewer's CREDIT and RESIZE come back as frames.
        let mut got = Vec::new();
        for _ in 0..2 {
            let mut header = [0u8; wire::HEADER];
            reader.read_exact(&mut header).await.unwrap();
            let (channel, kind, len) = wire::decode_header(&header).unwrap();
            let mut payload = vec![0; len];
            reader.read_exact(&mut payload).await.unwrap();
            got.push((channel, kind, payload));
        }
        assert_eq!(got[0], (5, wire::CREDIT, 10u32.to_le_bytes().to_vec()));
        assert_eq!(got[1], (5, wire::RESIZE, vec![100, 0, 30, 0]));
        sw.write_all(&wire::encode(5, wire::CLOSE, br#"{"reason":"exited","exit_code":0,"signal":null}"#))
            .await
            .unwrap();
    });

    let (client, hello) = Client::framed(cr, cw).await.unwrap();
    assert!(hello.framed);
    assert!(hello.features.iter().any(|f| f == "automatic_input"));

    let attach: types::TerminalAttachParams =
        serde_json::from_value(json!({"terminal": "t7", "cols": 100, "rows": 30})).unwrap();
    let attached = client.call::<methods::TerminalAttach>(&attach).await.unwrap();
    assert_eq!(attached.channel, 5);
    assert!(attached.automatic_input);
    // Frames that arrived before this call are kept for the stream.
    let mut stream = client.stream(attached.channel);
    let mut bytes = Vec::new();
    while bytes.len() < 10 {
        let frame = stream.recv().await.unwrap();
        assert_eq!(frame.kind, wire::DATA);
        bytes.extend(frame.payload);
    }
    assert_eq!(bytes, b"\x1b[2J$ ls\r\n");
    stream.credit(bytes.len() as u32).unwrap();
    stream.resize(100, 30).unwrap();
    let close = stream.recv().await.unwrap();
    assert_eq!(close.kind, wire::CLOSE);
    core.await.unwrap();
}
