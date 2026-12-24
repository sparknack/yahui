use super::*;
use serde_json::{json, Value};
use yahui_protocol::catalog::CatalogSnapshot;

const NOW: i64 = 1_796_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;

/// RFC 3339 of `ms` (UTC, milliseconds), as a source writes `shown_at`.
fn rfc3339(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Civil date from days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, s, f) = (rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{f:03}Z")
}

/// A machine with one runtime (`caps`) and workspaces `(id, shown_at ms)`.
fn snapshot(m: &str, caps: &[&str], ws: &[(&str, Option<i64>)]) -> CatalogSnapshot {
    let rt = format!("rt-{m}");
    let workspaces: Vec<Value> = ws
        .iter()
        .enumerate()
        .map(|(i, (id, shown))| {
            let mut w = json!({"id": id, "runtime_id": rt, "label": id, "order": i,
                               "active_tab_id": null, "worktree": null, "branch": null, "revision": "1"});
            if let Some(t) = shown {
                w["shown_at"] = json!(rfc3339(*t));
            }
            w
        })
        .collect();
    let snap = json!({"machine_id": m, "revision": "1",
        "runtimes": [{"id": rt, "machine_id": m, "backend": "herdr", "session_name": "default",
            "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x",
            "capabilities": caps}],
        "workspaces": workspaces, "tabs": [], "panes": [], "terminals": []});
    serde_json::from_value(snap).unwrap()
}

fn catalog(m: &str, caps: &[&str], ws: &[(&str, Option<i64>)]) -> CatalogState {
    CatalogState::from_snapshot(snapshot(m, caps, ws)).unwrap()
}

fn own(m: &str, w: &str, at_ms: i64) -> Shown {
    Shown { machine_id: m.into(), workspace_id: w.into(), at_ms }
}

fn ids(r: &[Shown]) -> Vec<String> {
    r.iter().map(|s| format!("{}/{}", s.machine_id, s.workspace_id)).collect()
}

#[test]
fn the_parser_reads_what_the_test_writes() {
    assert_eq!(crate::usage::unix_ms(&rfc3339(NOW)), Some(NOW));
    assert_eq!(crate::usage::unix_ms(&rfc3339(NOW - 25 * HOUR)), Some(NOW - 25 * HOUR));
}

/// Two machines' times and this device's visits: every workspace shown on
/// any device in the last 24 hours, the latest first.
#[test]
fn two_machines_and_this_device() {
    let a = MachineId::from("machine-a");
    let b = MachineId::from("machine-b");
    let ca = catalog("machine-a", &[WORKSPACE_SHOWN], &[("w1", Some(NOW - 2 * HOUR)), ("w2", None)]);
    let cb = catalog("machine-b", &[WORKSPACE_SHOWN], &[("w1", Some(NOW - HOUR)), ("w3", Some(NOW - 30 * HOUR))]);
    let cats = [(&a, &ca), (&b, &cb)];
    assert_eq!(ids(&recent(&cats, &[], NOW)), ["machine-b/w1", "machine-a/w1"], "the other devices' visits");
    let r = recent(&cats, &[own("machine-a", "w2", NOW - 3 * HOUR)], NOW);
    assert_eq!(ids(&r), ["machine-b/w1", "machine-a/w1", "machine-a/w2"], "and this device's own");
    assert!(recent(&[], &[], NOW).is_empty());
}

/// The later of this device's visit and the machine's time counts.
#[test]
fn the_later_of_the_two_times() {
    let a = MachineId::from("machine-a");
    // The machine's time is older than 24 hours; this device's visit is not.
    let ca = catalog("machine-a", &[WORKSPACE_SHOWN], &[("w1", Some(NOW - 30 * HOUR)), ("w2", Some(NOW - HOUR))]);
    let r = recent(&[(&a, &ca)], &[own("machine-a", "w1", NOW - 5 * HOUR), own("machine-a", "w2", NOW - 20 * HOUR)], NOW);
    assert_eq!(r, vec![own("machine-a", "w2", NOW - HOUR), own("machine-a", "w1", NOW - 5 * HOUR)]);
    // This device's visit is older than 24 hours; the machine's is not.
    let r = recent(&[(&a, &ca)], &[own("machine-a", "w2", NOW - 40 * HOUR)], NOW);
    assert_eq!(r, vec![own("machine-a", "w2", NOW - HOUR)]);
}

/// Less than 24 hours old is recent; 24 hours is not.
#[test]
fn the_24_hours_edge() {
    let a = MachineId::from("machine-a");
    let ca = catalog("machine-a", &[WORKSPACE_SHOWN], &[("w1", Some(NOW - WINDOW_MS + 1)), ("w2", Some(NOW - WINDOW_MS))]);
    assert_eq!(ids(&recent(&[(&a, &ca)], &[], NOW)), ["machine-a/w1"]);
    let mine = [own("machine-a", "w3", NOW - WINDOW_MS + 1), own("machine-a", "w4", NOW - WINDOW_MS)];
    assert_eq!(ids(&recent(&[], &mine, NOW)), ["machine-a/w3"]);
    // A source clock ahead of this device's: still recent.
    let ahead = catalog("machine-a", &[WORKSPACE_SHOWN], &[("w5", Some(NOW + 5 * 60_000))]);
    assert_eq!(ids(&recent(&[(&a, &ahead)], &[], NOW)), ["machine-a/w5"]);
}

/// A machine whose source keeps no times (no capability, no `shown_at`):
/// only this device's visits count there; a visit of a machine whose
/// catalog is not kept counts as well.
#[test]
fn a_machine_without_the_capability_uses_this_device_s_visits() {
    let old = MachineId::from("machine-old");
    let c = catalog("machine-old", &["tab.create"], &[("w1", None), ("w2", None)]);
    assert!(recent(&[(&old, &c)], &[], NOW).is_empty());
    let r = recent(&[(&old, &c)], &[own("machine-old", "w2", NOW - HOUR), own("machine-gone", "w9", NOW - 2 * HOUR)], NOW);
    assert_eq!(ids(&r), ["machine-old/w2", "machine-gone/w9"]);
    assert_eq!(shown_runtime(&c, &"w2".into()), None, "nothing is sent to it");
}

/// The send goes to the workspace's runtime when it lists the capability.
#[test]
fn the_send_goes_only_where_the_capability_is_listed() {
    let c = catalog("machine-a", &["tab.create", WORKSPACE_SHOWN], &[("w1", None)]);
    assert_eq!(shown_runtime(&c, &"w1".into()), Some(RuntimeId::from("rt-machine-a")));
    assert_eq!(shown_runtime(&c, &"missing".into()), None, "not in the catalog");
    let old = catalog("machine-a", &["tab.create", "workspace.shown:other"], &[("w1", None)]);
    assert_eq!(shown_runtime(&old, &"w1".into()), None);
}

/// At most one send a minute per workspace; a failed one does not hold
/// the next visit back.
#[test]
fn at_most_one_send_a_minute_per_workspace() {
    let mut s = ShownSends::default();
    let t = Instant::now();
    let w1 = (MachineId::from("machine-a"), WorkspaceId::from("w1"));
    let w2 = (MachineId::from("machine-b"), WorkspaceId::from("w1"));
    assert!(s.take(&w1, t));
    assert!(!s.take(&w1, t + Duration::from_secs(59)), "within the minute");
    assert!(s.take(&w2, t + Duration::from_secs(1)), "another machine's workspace is another workspace");
    assert!(s.take(&w1, t + SEND_EVERY), "a minute later");
    assert!(!s.take(&w1, t + SEND_EVERY + Duration::from_secs(1)));
    s.forget(&w1);
    assert!(s.take(&w1, t + SEND_EVERY + Duration::from_secs(2)), "after a failed send");
}

/// An unreachable machine's kept catalog still counts: the client's
/// projection reads every kept catalog, held or stale ones included.
#[tokio::test]
async fn an_unreachable_machine_s_kept_times_count() {
    let dir = std::env::temp_dir().join(format!("yahui-recent-kept-{}", std::process::id()));
    let path = dir.join("start-cache.json");
    let m = MachineId::from("machine-a");
    let listed = json!({"id": "machine-a", "label": "box", "transport": "ssh", "enabled": true,
        "order": 0, "connection": "online", "last_error": null,
        "protocols": {"catalog": 1}, "upgrade_required": []});
    let mut book = crate::kept::KeptBook::default();
    book.set_hub("gw-0", "h1", vec![serde_json::from_value(listed).unwrap()]);
    book.set_catalog(&m, "c1", snapshot("machine-a", &[WORKSPACE_SHOWN], &[("w1", Some(NOW - HOUR)), ("w2", None)]));
    crate::kept::write(&path, &book.to_bytes()).unwrap();
    let opts = crate::client::ClientOptions {
        kept: Some(path.clone()),
        discovery_limit: Duration::from_secs(600),
        ..Default::default()
    };
    // No hub answers: the machine is only what the last run kept.
    let invite = crate::invite::Invite::local("gw-0", std::path::Path::new("/nonexistent/hub.sock"));
    let c = Client::start(vec![invite], opts);
    c.watch_catalog(&m);
    assert!(c.catalog(&m).expect("the kept catalog").stale);
    assert_eq!(ids(&c.recent(&[], NOW)), ["machine-a/w1"], "held");
    c.inner.settle_by_limit();
    assert!(!c.machines()[0].reachable && !c.catalog(&m).unwrap().held);
    assert_eq!(ids(&c.recent(&[], NOW)), ["machine-a/w1"], "judged unreachable");
    assert_eq!(ids(&c.recent(&[own("machine-a", "w2", NOW - 2 * HOUR)], NOW)), ["machine-a/w1", "machine-a/w2"]);
    c.shutdown();
}
