use yahui_protocol::version::*;

fn ranges(items: &[(&str, u32, u32)]) -> ProtocolRanges {
    items
        .iter()
        .map(|(n, a, b)| (n.to_string(), VersionRange::new(*a, *b)))
        .collect()
}

fn versions(items: &[(&str, u32)]) -> ProtocolVersions {
    items.iter().map(|(n, v)| (n.to_string(), *v)).collect()
}

#[test]
fn negotiate_table() {
    struct Case {
        name: &'static str,
        local: ProtocolRanges,
        remote: ProtocolRanges,
        want: ProtocolVersions,
    }
    let cases = [
        Case {
            name: "identical",
            local: ranges(&[("catalog", 1, 1), ("terminal", 1, 1)]),
            remote: ranges(&[("catalog", 1, 1), ("terminal", 1, 1)]),
            want: versions(&[("catalog", 1), ("terminal", 1)]),
        },
        Case {
            name: "highest common version wins",
            local: ranges(&[("catalog", 2, 3)]),
            remote: ranges(&[("catalog", 1, 4)]),
            want: versions(&[("catalog", 3)]),
        },
        Case {
            name: "remote newer by one: overlap on old version",
            local: ranges(&[("catalog", 1, 2)]),
            remote: ranges(&[("catalog", 2, 3)]),
            want: versions(&[("catalog", 2)]),
        },
        Case {
            name: "remote older by one: overlap on old version",
            local: ranges(&[("catalog", 2, 3)]),
            remote: ranges(&[("catalog", 1, 2)]),
            want: versions(&[("catalog", 2)]),
        },
        Case {
            name: "no intersection omits only that protocol",
            local: ranges(&[("catalog", 3, 4), ("terminal", 1, 1)]),
            remote: ranges(&[("catalog", 1, 2), ("terminal", 1, 2)]),
            want: versions(&[("terminal", 1)]),
        },
        Case {
            name: "protocol offered by one side only is omitted",
            local: ranges(&[("catalog", 1, 1), ("terminal", 1, 1)]),
            remote: ranges(&[("catalog", 1, 1), ("terminal", 1, 1), ("agent", 1, 1)]),
            want: versions(&[("catalog", 1), ("terminal", 1)]),
        },
        Case {
            name: "inverted range supports nothing",
            local: ranges(&[("catalog", 1, 1)]),
            remote: ranges(&[("catalog", 2, 1)]),
            want: versions(&[]),
        },
        Case {
            name: "nothing in common at all",
            local: ranges(&[("catalog", 5, 6)]),
            remote: ranges(&[("terminal", 1, 1)]),
            want: versions(&[]),
        },
    ];
    for c in cases {
        assert_eq!(negotiate(&c.local, &c.remote), c.want, "{}", c.name);
        assert_eq!(
            negotiate(&c.remote, &c.local),
            c.want,
            "{} (symmetric)",
            c.name
        );
    }
}

#[test]
fn supported_ranges_are_current_versions() {
    let s = supported_ranges();
    assert_eq!(s["catalog"], VersionRange::new(1, CATALOG_VERSION));
    assert_eq!(s["terminal"], VersionRange::new(1, TERMINAL_VERSION));
    assert_eq!(s["agent"], VersionRange::new(1, AGENT_VERSION));
    assert_eq!(VersionRange::window(5), VersionRange::new(4, 5));
    assert_eq!(VersionRange::window(1), VersionRange::new(1, 1));
}

#[test]
fn hub_reports_client_hub_source_intersection() {
    // Hub supports catalog 2..3; client 1..2; source 2..2 -> catalog 2 for this machine.
    let hub = ranges(&[("catalog", 2, 3), ("terminal", 1, 1)]);
    let source = ranges(&[("catalog", 2, 2), ("terminal", 1, 2)]);
    let client = ranges(&[("catalog", 1, 2), ("terminal", 1, 1)]);
    let hub_source = intersect_ranges(&hub, &source);
    assert_eq!(hub_source, ranges(&[("catalog", 2, 2), ("terminal", 1, 1)]));
    assert_eq!(
        negotiate(&client, &hub_source),
        versions(&[("catalog", 2), ("terminal", 1)])
    );
}

#[test]
fn too_old_table() {
    use Party::*;
    let r = VersionRange::new;
    type Case = (&'static str, Vec<(Party, VersionRange)>, Vec<Party>);
    let cases: Vec<Case> = vec![
        (
            "all compatible",
            vec![(Client, r(1, 2)), (Hub, r(2, 3)), (Source, r(2, 2))],
            vec![],
        ),
        (
            "source too old",
            vec![(Client, r(2, 3)), (Hub, r(2, 3)), (Source, r(1, 1))],
            vec![Source],
        ),
        (
            "client too old",
            vec![(Client, r(1, 1)), (Hub, r(2, 3)), (Source, r(2, 3))],
            vec![Client],
        ),
        (
            "hub too old",
            vec![(Client, r(3, 4)), (Hub, r(1, 2)), (Source, r(3, 4))],
            vec![Hub],
        ),
        (
            "client and source too old",
            vec![(Client, r(1, 1)), (Hub, r(3, 4)), (Source, r(1, 2))],
            vec![Client, Source],
        ),
        (
            "pairwise disjoint chain",
            vec![(Client, r(1, 1)), (Hub, r(2, 2)), (Source, r(3, 3))],
            vec![Client, Hub],
        ),
        (
            "inverted range",
            vec![(Client, r(1, 1)), (Hub, r(2, 1)), (Source, r(1, 1))],
            vec![Hub],
        ),
    ];
    for (name, input, want) in cases {
        assert_eq!(too_old(&input), want, "{name}");
    }
}

#[test]
fn range_wire_shape() {
    let r: VersionRange = serde_json::from_str("[1,2]").unwrap();
    assert_eq!(r, VersionRange::new(1, 2));
    assert_eq!(serde_json::to_string(&r).unwrap(), "[1,2]");
    assert!(serde_json::from_str::<VersionRange>("[1]").is_err());
    assert!(serde_json::from_str::<VersionRange>("[1,2,3]").is_err());
}

/// `session.hello` `compression`: offered by the client, agreed by the hub;
/// a peer that does not know it sends nothing and reads nothing, so the
/// other side sends every frame as it is.
#[test]
fn hello_compression_wire_shape_and_old_peers() {
    let new_params: HelloParams = serde_json::from_value(serde_json::json!({
        "protocols": {"catalog": [1, 1]}, "device_id": "dev-1",
        "client": {"platform": "ios", "version": "0.1"}, "compression": ["deflate"]
    }))
    .unwrap();
    assert_eq!(new_params.compression, vec!["deflate".to_owned()]);
    assert_eq!(
        serde_json::to_value(&new_params).unwrap()["compression"],
        serde_json::json!(["deflate"])
    );
    // An older client: no list, nothing compressed; written without it.
    let old_params: HelloParams = serde_json::from_value(serde_json::json!({
        "protocols": {"catalog": [1, 1]}, "device_id": "dev-1",
        "client": {"platform": "ios", "version": "0.1"}
    }))
    .unwrap();
    assert!(old_params.compression.is_empty());
    assert!(serde_json::to_value(&old_params)
        .unwrap()
        .get("compression")
        .is_none());

    let result = |extra: serde_json::Value| -> HelloResult {
        let mut v = serde_json::json!({
            "gateway_id": "gw-1", "protocols": {"catalog": 1}, "capabilities": [],
            "cache_epoch": "c1",
            "connection": {"id": "conn-1", "route": "direct", "endpoint_id": null, "authenticated": true},
            "limits": {"max_message_bytes": 4194304, "max_page_items": 200, "max_watch_queue_bytes": 4194304}
        });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    };
    assert_eq!(
        result(serde_json::json!({"compression": "deflate"}))
            .compression
            .as_deref(),
        Some("deflate")
    );
    // An older hub: no field, the client never compresses.
    let old = result(serde_json::json!({}));
    assert_eq!(old.compression, None);
    assert!(serde_json::to_value(&old)
        .unwrap()
        .get("compression")
        .is_none());
}
