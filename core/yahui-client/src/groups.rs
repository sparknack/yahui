//! Workspace Groups in the client (docs/01-overview/01.08-workspace-groups.md
//! "Client library and projection"; protocol/workspace-groups.md).
//!
//! - **Stores.** Every machine whose source speaks `groups` may hold groups
//!   (most hold none). The client keeps the last snapshot of each store it
//!   heard from in a [`GroupsBook`]: its revision, its groups, and whether
//!   the store is reachable now ([`StoreState`]).
//! - **Watching** lives next to the catalog watches in [`crate::client`]:
//!   with [`crate::Client::watch_groups`] on, every machine whose selected
//!   route lists `groups` gets a `groups.watch` on that route; a route
//!   switch watches again on the new route; a machine without a route marks
//!   its store offline; a machine that leaves every hub's list takes its
//!   store away (Gone). Changes come as [`crate::Event::GroupsChanged`].
//! - **Cache file.** The app names one file
//!   ([`crate::ClientOptions::groups_cache`]): read at start (every store
//!   [`StoreState::Cached`]), rewritten after each change. A missing or
//!   unreadable file is an empty book. Display only.
//! - **Writes** ([`crate::Client::groups_create`] and the others) go to the
//!   group's own store over its current route and never change the book:
//!   the store's next snapshot does. Their params are built by the
//!   `*_request` functions here. Errors are the protocol's reason codes;
//!   [`NO_ROUTE`] when no hub reaches the store.

use crate::conn::CallError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use yahui_protocol::error::{ApiError, ApiErrorCode, Retry};
use yahui_protocol::groups::{
    validate_name, GroupId, GroupMember, WorkspaceGroup, GROUPS_ADD_MEMBER, GROUPS_CREATE,
    GROUPS_DELETE, GROUPS_REMOVE_MEMBER, GROUPS_RENAME,
};
use yahui_protocol::{MachineId, Revision};

/// The code of a write no hub can carry: the store machine is not reachable
/// through any hub (nothing is queued).
pub const NO_ROUTE: &str = "no_route";

/// Where a store's groups come from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreState {
    /// Read from the cache file; the store has not answered since the start.
    Cached,
    /// Watched: the latest snapshot.
    Live,
    /// The last snapshot; no route reaches the store machine now.
    Offline,
}

/// The last snapshot of one store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupStore {
    /// The store machine.
    pub machine_id: MachineId,
    /// Names the store (made anew only when the source lost its state):
    /// revisions compare only within one.
    pub cache_epoch: String,
    pub revision: Revision,
    /// In the store's order (the order of creation).
    pub groups: Vec<WorkspaceGroup>,
    pub state: StoreState,
}

/// The last snapshot of every store this client heard from, in the order
/// they were first heard from (the projection orders them by machine).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupsBook {
    stores: Vec<GroupStore>,
}

/// The cache file: one JSON object of every store.
#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    stores: Vec<CachedStore>,
}

#[derive(Serialize, Deserialize)]
struct CachedStore {
    machine_id: MachineId,
    cache_epoch: String,
    revision: Revision,
    groups: Vec<WorkspaceGroup>,
}

const CACHE_VERSION: u32 = 1;

impl GroupsBook {
    pub fn stores(&self) -> &[GroupStore] {
        &self.stores
    }

    pub fn get(&self, machine: &MachineId) -> Option<&GroupStore> {
        self.stores.iter().find(|s| &s.machine_id == machine)
    }

    /// A snapshot of the store (a `groups.watch` answer or a
    /// `groups.changed` notification): it replaces the kept list when it
    /// names another store (`cache_epoch`: the source made its store anew)
    /// or has a newer revision; an older or equal revision of the same store
    /// is ignored. Either way the store answered, so it is live. Returns
    /// whether anything changed.
    pub fn install(
        &mut self,
        machine: &MachineId,
        cache_epoch: &str,
        revision: Revision,
        groups: Vec<WorkspaceGroup>,
    ) -> bool {
        let Some(s) = self.stores.iter_mut().find(|s| &s.machine_id == machine) else {
            self.stores.push(GroupStore {
                machine_id: machine.clone(),
                cache_epoch: cache_epoch.to_owned(),
                revision,
                groups,
                state: StoreState::Live,
            });
            return true;
        };
        let mut changed = s.state != StoreState::Live;
        s.state = StoreState::Live;
        let newer = s.cache_epoch != cache_epoch
            || revision.numeric_cmp(&s.revision) == std::cmp::Ordering::Greater;
        if newer {
            changed |= s.revision != revision || s.groups != groups || s.cache_epoch != cache_epoch;
            s.cache_epoch = cache_epoch.to_owned();
            s.revision = revision;
            s.groups = groups;
        }
        changed
    }

    /// No route reaches the store machine: a live store becomes offline (a
    /// cached one stays cached). Returns whether anything changed.
    pub fn mark_offline(&mut self, machine: &MachineId) -> bool {
        match self.stores.iter_mut().find(|s| &s.machine_id == machine) {
            Some(s) if s.state == StoreState::Live => {
                s.state = StoreState::Offline;
                true
            }
            _ => false,
        }
    }

    /// The store machine left every hub's list (Gone). Returns whether a
    /// store was kept for it.
    pub fn remove(&mut self, machine: &MachineId) -> bool {
        let before = self.stores.len();
        self.stores.retain(|s| &s.machine_id != machine);
        self.stores.len() != before
    }

    /// The cache file's bytes (states are not kept: a read file is cached).
    pub fn to_cache(&self) -> Vec<u8> {
        let f = CacheFile {
            version: CACHE_VERSION,
            stores: self
                .stores
                .iter()
                .map(|s| CachedStore {
                    machine_id: s.machine_id.clone(),
                    cache_epoch: s.cache_epoch.clone(),
                    revision: s.revision.clone(),
                    groups: s.groups.clone(),
                })
                .collect(),
        };
        serde_json::to_vec(&f).expect("plain values serialize")
    }

    /// A book from a cache file's bytes, every store [`StoreState::Cached`].
    /// Bytes that do not decode, or another version, give an empty book.
    pub fn from_cache(bytes: &[u8]) -> GroupsBook {
        let Ok(f) = serde_json::from_slice::<CacheFile>(bytes) else {
            return GroupsBook::default();
        };
        if f.version != CACHE_VERSION {
            return GroupsBook::default();
        }
        let mut book = GroupsBook::default();
        for s in f.stores {
            if book.get(&s.machine_id).is_none() {
                book.stores.push(GroupStore {
                    machine_id: s.machine_id,
                    cache_epoch: s.cache_epoch,
                    revision: s.revision,
                    groups: s.groups,
                    state: StoreState::Cached,
                });
            }
        }
        book
    }
}

/// The book kept in `path` (empty when the file is missing or unreadable).
pub fn load_cache(path: &Path) -> GroupsBook {
    match std::fs::read(path) {
        Ok(b) => GroupsBook::from_cache(&b),
        Err(_) => GroupsBook::default(),
    }
}

/// Writes `book` to `path` atomically (a file beside it, then a rename;
/// readable by the user only).
pub fn save_cache(path: &Path, book: &GroupsBook) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(&book.to_cache())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------
// Writes

/// A write's method and params.
pub type GroupsRequest = (&'static str, Value);

/// `groups.create` of a new group `group_id` named `name` (checked and
/// trimmed here: `invalid_name` before anything is sent) on `store`.
pub fn create_request(
    store: &MachineId,
    group_id: &GroupId,
    name: &str,
    members: &[GroupMember],
) -> Result<GroupsRequest, ApiError> {
    let name = validate_name(name)?;
    let mut p = json!({"machine_id": store, "group_id": group_id, "name": name});
    if !members.is_empty() {
        p["members"] = json!(members);
    }
    Ok((GROUPS_CREATE, p))
}

/// `groups.rename` (the name checked and trimmed here).
pub fn rename_request(
    store: &MachineId,
    group_id: &GroupId,
    name: &str,
) -> Result<GroupsRequest, ApiError> {
    let name = validate_name(name)?;
    Ok((
        GROUPS_RENAME,
        json!({"machine_id": store, "group_id": group_id, "name": name}),
    ))
}

/// `groups.delete`.
pub fn delete_request(store: &MachineId, group_id: &GroupId) -> GroupsRequest {
    (
        GROUPS_DELETE,
        json!({"machine_id": store, "group_id": group_id}),
    )
}

/// `groups.add_member` of `member` (the workspace's machine, not the store).
pub fn add_member_request(
    store: &MachineId,
    group_id: &GroupId,
    member: &GroupMember,
) -> GroupsRequest {
    (
        GROUPS_ADD_MEMBER,
        json!({"machine_id": store, "group_id": group_id, "member": member}),
    )
}

/// `groups.remove_member` of every member in `members` (one change).
pub fn remove_members_request(
    store: &MachineId,
    group_id: &GroupId,
    members: &[GroupMember],
) -> GroupsRequest {
    (
        GROUPS_REMOVE_MEMBER,
        json!({"machine_id": store, "group_id": group_id, "members": members}),
    )
}

/// [`NO_ROUTE`] for `store`.
pub fn no_route(store: &MachineId) -> ApiError {
    ApiError::new(
        NO_ROUTE,
        format!("no hub reaches machine {store}"),
        Retry::Safe,
    )
}

/// A failed write as the protocol's reason code: the hub's or source's
/// error as it came; a connection that ended before the answer, or no
/// answer in time, `runtime_offline` (the result is unknown; writes are
/// idempotent, so the user may repeat it).
pub fn write_error(e: CallError) -> ApiError {
    if let Some(a) = e.api() {
        return a;
    }
    match e {
        CallError::Closed => ApiError::new(
            ApiErrorCode::RuntimeOffline,
            "the connection ended before the answer",
            Retry::Safe,
        ),
        other => ApiError::new("internal", other.to_string(), Retry::Never),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(id: &str, name: &str, members: &[(&str, &str)]) -> WorkspaceGroup {
        WorkspaceGroup {
            id: id.into(),
            name: name.into(),
            members: members
                .iter()
                .map(|(m, w)| GroupMember {
                    machine_id: (*m).into(),
                    workspace_id: (*w).into(),
                })
                .collect(),
        }
    }

    fn rev(s: &str) -> Revision {
        serde_json::from_value(serde_json::json!(s)).unwrap()
    }

    /// Within one store (`cache_epoch`) a newer revision replaces and an
    /// older or equal one is ignored (numbers compared as numbers); a
    /// snapshot of another `cache_epoch` (the store made anew) replaces
    /// whatever its revision. Any snapshot makes the store live.
    #[test]
    fn a_newer_revision_replaces_an_older_one_is_ignored() {
        let a = MachineId::from("mach_a");
        let mut b = GroupsBook::default();
        assert!(b.install(&a, "c1", rev("9"), vec![g("grp_1", "Release", &[])]));
        assert_eq!(b.get(&a).unwrap().state, StoreState::Live);
        assert!(b.install(&a, "c1", rev("10"), vec![g("grp_1", "Release 2", &[])]));
        assert_eq!(b.get(&a).unwrap().groups[0].name, "Release 2");
        assert!(!b.install(&a, "c1", rev("9"), vec![]), "older");
        assert!(!b.install(&a, "c1", rev("10"), vec![]), "equal");
        assert_eq!(b.get(&a).unwrap().revision, rev("10"));
        assert_eq!(b.get(&a).unwrap().groups.len(), 1);
        // "11" > "10" as numbers.
        assert!(b.install(&a, "c1", rev("11"), vec![]));
        assert!(b.get(&a).unwrap().groups.is_empty());
        // The store made anew starts again at "0": it replaces.
        assert!(b.install(&a, "c2", rev("0"), vec![g("grp_3", "Fresh", &[])]));
        let s = b.get(&a).unwrap();
        assert_eq!(
            (s.cache_epoch.as_str(), s.revision.as_str(), s.groups.len()),
            ("c2", "0", 1)
        );
        assert!(
            !b.install(&a, "c2", rev("0"), vec![g("grp_3", "Fresh", &[])]),
            "the same: no change"
        );
        // A store not kept yet is taken.
        let c = MachineId::from("mach_c");
        assert!(b.install(&c, "e", rev("1"), vec![g("grp_2", "C", &[])]));
        assert_eq!(
            b.stores()
                .iter()
                .map(|s| s.machine_id.as_str())
                .collect::<Vec<_>>(),
            ["mach_a", "mach_c"]
        );
    }

    #[test]
    fn offline_marking_and_gone() {
        let a = MachineId::from("mach_a");
        let mut b = GroupsBook::from_cache(
            &GroupsBook {
                stores: vec![GroupStore {
                    machine_id: a.clone(),
                    cache_epoch: "c1".into(),
                    revision: rev("3"),
                    groups: vec![g("grp_1", "R", &[("mach_b", "ws_1")])],
                    state: StoreState::Live,
                }],
            }
            .to_cache(),
        );
        assert_eq!(b.get(&a).unwrap().state, StoreState::Cached);
        assert!(!b.mark_offline(&a), "a cached store stays cached");
        let same = b.get(&a).unwrap().groups.clone();
        assert!(b.install(&a, "c1", rev("3"), same.clone()), "cached → live");
        assert_eq!(b.get(&a).unwrap().state, StoreState::Live);
        assert!(b.mark_offline(&a));
        assert!(!b.mark_offline(&a));
        assert_eq!(b.get(&a).unwrap().state, StoreState::Offline);
        assert_eq!(
            b.get(&a).unwrap().groups.len(),
            1,
            "the last snapshot stays"
        );
        assert!(b.install(&a, "c1", rev("3"), same), "offline → live");
        assert!(!b.mark_offline(&MachineId::from("other")));
        assert!(b.remove(&a));
        assert!(!b.remove(&a));
        assert!(b.stores().is_empty());
    }

    #[test]
    fn the_cache_file_round_trips_and_a_bad_one_is_ignored() {
        let mut b = GroupsBook::default();
        b.install(
            &"mach_a".into(),
            "c1",
            rev("12"),
            vec![
                g(
                    "grp_1",
                    "Release",
                    &[("mach_a", "ws_7k2"), ("mach_b", "ws_91c")],
                ),
                g("grp_2", "Frontend", &[]),
            ],
        );
        b.install(&"mach_b".into(), "c9", rev("1"), vec![]);
        b.mark_offline(&"mach_b".into());
        let back = GroupsBook::from_cache(&b.to_cache());
        assert_eq!(back.stores().len(), 2);
        for (x, y) in back.stores().iter().zip(b.stores()) {
            assert_eq!(
                (&x.machine_id, &x.cache_epoch, &x.revision, &x.groups),
                (&y.machine_id, &y.cache_epoch, &y.revision, &y.groups)
            );
            assert_eq!(x.state, StoreState::Cached);
        }
        assert_eq!(GroupsBook::from_cache(b"{not json"), GroupsBook::default());
        assert_eq!(GroupsBook::from_cache(b""), GroupsBook::default());
        assert_eq!(
            GroupsBook::from_cache(br#"{"version": 2, "stores": []}"#),
            GroupsBook::default()
        );
        assert_eq!(
            GroupsBook::from_cache(br#"{"version": 1, "stores": [{"machine_id": "m"}]}"#),
            GroupsBook::default(),
            "a store without its fields"
        );

        // Through a file: written whole, only for the user; read back.
        let dir = std::env::temp_dir().join(format!("yahui-groups-cache-{}", std::process::id()));
        let path = dir.join("sub").join("groups.json");
        assert_eq!(load_cache(&path), GroupsBook::default(), "missing file");
        save_cache(&path, &b).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(load_cache(&path).stores().len(), 2);
        std::fs::write(&path, b"garbage").unwrap();
        assert_eq!(load_cache(&path), GroupsBook::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The writes' params are the protocol's (protocol/workspace-groups.md).
    #[test]
    fn writes_encode_the_protocol_params() {
        let store = MachineId::from("mach_a");
        let gid = GroupId::from("grp_4f7q2m9x0k3c8v1b6n5t2r7w9e");
        let ws = GroupMember {
            machine_id: "mach_b".into(),
            workspace_id: "ws_91c".into(),
        };
        let (m, p) = create_request(&store, &gid, "  Release ", std::slice::from_ref(&ws)).unwrap();
        assert_eq!(m, "groups.create");
        assert_eq!(
            p,
            json!({"machine_id": "mach_a", "group_id": "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e", "name": "Release",
                   "members": [{"machine_id": "mach_b", "workspace_id": "ws_91c"}]})
        );
        let (_, p) = create_request(&store, &gid, "Release", &[]).unwrap();
        assert!(p.get("members").is_none(), "left out when empty");
        assert_eq!(
            create_request(&store, &gid, "   ", &[]).unwrap_err().code,
            ApiErrorCode::InvalidName
        );
        assert_eq!(
            create_request(&store, &gid, &"x".repeat(65), &[])
                .unwrap_err()
                .code,
            ApiErrorCode::InvalidName
        );
        let (m, p) = rename_request(&store, &gid, "Frontend\t").unwrap();
        assert_eq!(m, "groups.rename");
        assert_eq!(
            p,
            json!({"machine_id": "mach_a", "group_id": gid, "name": "Frontend"})
        );
        assert_eq!(
            rename_request(&store, &gid, "a\nb").unwrap_err().code,
            ApiErrorCode::InvalidName
        );
        let (m, p) = delete_request(&store, &gid);
        assert_eq!(
            (m, p),
            (
                "groups.delete",
                json!({"machine_id": "mach_a", "group_id": gid})
            )
        );
        let (m, p) = add_member_request(&store, &gid, &ws);
        assert_eq!(m, "groups.add_member");
        assert_eq!(
            p,
            json!({"machine_id": "mach_a", "group_id": gid,
                   "member": {"machine_id": "mach_b", "workspace_id": "ws_91c"}})
        );
        let two = [
            GroupMember {
                machine_id: "mach_a".into(),
                workspace_id: "ws_7k2".into(),
            },
            ws,
        ];
        let (m, p) = remove_members_request(&store, &gid, &two);
        assert_eq!(m, "groups.remove_member");
        assert_eq!(
            p,
            json!({"machine_id": "mach_a", "group_id": gid,
                   "members": [{"machine_id": "mach_a", "workspace_id": "ws_7k2"},
                               {"machine_id": "mach_b", "workspace_id": "ws_91c"}]})
        );
    }

    #[test]
    fn write_errors_keep_the_reason_code() {
        let api = ApiError::new(ApiErrorCode::GroupNotFound, "gone", Retry::Never);
        let e = write_error(CallError::Rpc(api.clone().into()));
        assert_eq!(e, api);
        assert_eq!(
            write_error(CallError::Closed).code,
            ApiErrorCode::RuntimeOffline
        );
        assert_eq!(
            write_error(CallError::Timeout(std::time::Duration::from_secs(1))).code,
            ApiErrorCode::RuntimeOffline
        );
        assert_eq!(no_route(&"m".into()).code.as_str(), NO_ROUTE);
    }

    // -- Through a client, against hubs played here --------------------------

    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_frame(s: &mut tokio::net::unix::OwnedReadHalf) -> Option<Value> {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).await.ok()?;
        serde_json::from_slice(&b).ok()
    }

    struct PlayedHub {
        /// Notifications to every connection.
        push: tokio::sync::broadcast::Sender<Value>,
        /// The `groups.watch` answer.
        snapshot: Arc<Mutex<Value>>,
        task: tokio::task::JoinHandle<()>,
    }

    /// A hub on a local socket: lists `machines`, lists `caps` in its hello,
    /// answers `groups.watch` with `snapshot` (watch id `gw-<idx>`), refuses
    /// writes to `grp_missing` with `group_not_found` and answers the other
    /// writes `{revision: "8"}`. Every request it reads goes to `seen` as
    /// `(idx, request)`. Aborting it ends its connections.
    fn played_hub(
        path: &Path,
        idx: usize,
        machines: Value,
        caps: Value,
        seen: tokio::sync::mpsc::UnboundedSender<(usize, Value)>,
    ) -> PlayedHub {
        let _ = std::fs::remove_file(path);
        let l = tokio::net::UnixListener::bind(path).unwrap();
        let (push, _) = tokio::sync::broadcast::channel(64);
        let snapshot = Arc::new(Mutex::new(json!({})));
        let (push2, snap2) = (push.clone(), snapshot.clone());
        let task = tokio::spawn(async move {
            let mut conns = tokio::task::JoinSet::new();
            while let Ok((sock, _)) = l.accept().await {
                let (seen, machines, caps, snap) =
                    (seen.clone(), machines.clone(), caps.clone(), snap2.clone());
                let mut notes = push2.subscribe();
                conns.spawn(async move {
                    let (mut rd, mut wr) = sock.into_split();
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                    let mut reader = tokio::task::JoinSet::new();
                    reader.spawn(async move {
                        while let Some(v) = read_frame(&mut rd).await {
                            if tx.send(v).is_err() {
                                return;
                            }
                        }
                    });
                    loop {
                        let out = tokio::select! {
                            v = rx.recv() => {
                                let Some(v) = v else { return };
                                let method = v["method"].as_str().unwrap_or("").to_owned();
                                let gid = v["params"]["group_id"].as_str().unwrap_or("").to_owned();
                                let _ = seen.send((idx, v.clone()));
                                let result = match method.as_str() {
                                    "session.hello" => json!({"gateway_id": format!("gw{idx}"), "capabilities": caps}),
                                    "machines.watch" => json!({"watch_id": "mw", "cache_epoch": "e", "seq": "0",
                                                               "snapshot": {"machines": machines}}),
                                    "groups.watch" => {
                                        let mut a = snap.lock().unwrap().clone();
                                        a["watch_id"] = json!(format!("gw-{idx}"));
                                        a
                                    }
                                    m if m.starts_with("groups.") && gid == "grp_missing" => {
                                        let e = ApiError::new(ApiErrorCode::GroupNotFound, "no such group", Retry::Never);
                                        let e = yahui_protocol::jsonrpc::RpcError::from(e);
                                        let b = json!({"jsonrpc": "2.0", "id": v["id"], "error": e});
                                        b
                                    }
                                    m if m.starts_with("groups.") => json!({"revision": "8"}),
                                    _ => json!({}),
                                };
                                if result.get("jsonrpc").is_some() {
                                    result
                                } else {
                                    json!({"jsonrpc": "2.0", "id": v["id"], "result": result})
                                }
                            }
                            n = notes.recv() => match n {
                                Ok(n) => n,
                                Err(_) => return,
                            },
                        };
                        let b = serde_json::to_vec(&out).unwrap();
                        if wr.write_all(&(b.len() as u32).to_be_bytes()).await.is_err() || wr.write_all(&b).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        PlayedHub {
            push,
            snapshot,
            task,
        }
    }

    fn machine(id: &str, protocols: Value) -> Value {
        json!({"id": id, "label": id, "transport": "ssh", "enabled": true, "order": 0,
               "connection": "online", "last_error": null, "protocols": protocols})
    }

    fn changed(idx: usize, seq: u64, revision: &str, groups: Value) -> Value {
        json!({"jsonrpc": "2.0", "method": "watch.event",
               "params": {"watch_id": format!("gw-{idx}"), "cache_epoch": "c1", "seq": seq.to_string(),
                          "type": "groups.changed", "data": {"revision": revision, "groups": groups}}})
    }

    fn store_of(c: &crate::Client, m: &str) -> Option<GroupStore> {
        c.groups().into_iter().find(|s| s.machine_id.as_str() == m)
    }

    /// The store machine is reached through two hubs (the first lets this
    /// device write, the second is read-only). Cached groups show at
    /// start; the store's watch goes over the selected route only, to the
    /// machine that speaks `groups` only; notifications with a newer
    /// revision replace, older ones are ignored; the cache file follows;
    /// writes carry the protocol's params and its reason codes; a route
    /// switch watches again on the new route; no route marks the store
    /// offline and a write fails with `no_route`. A cached store of a
    /// machine no hub lists is gone once every hub has listed its machines.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_client_watches_caches_and_writes_groups() {
        let dir = std::env::temp_dir().join(format!("yh-grp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1, cache) = (
            dir.join("h0.sock"),
            dir.join("h1.sock"),
            dir.join("groups.json"),
        );
        let mut before = GroupsBook::default();
        before.install(
            &"mach_s".into(),
            "c1",
            rev("3"),
            vec![g("grp_old", "Old", &[])],
        );
        before.install(
            &"mach_gone".into(),
            "c9",
            rev("1"),
            vec![g("grp_x", "Gone", &[])],
        );
        save_cache(&cache, &before).unwrap();

        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let all = json!([
            "groups.watch",
            "groups.create",
            "groups.rename",
            "groups.delete",
            "groups.add_member",
            "groups.remove_member"
        ]);
        let both = json!([
            machine("mach_s", json!({"catalog": 1, "groups": 1})),
            machine("mach_p", json!({"catalog": 1}))
        ]);
        let h0 = played_hub(&p0, 0, both.clone(), all, seen_tx.clone());
        let h1 = played_hub(&p1, 1, both, json!(["groups.watch"]), seen_tx);
        let release = json!([{"id": "grp_1", "name": "Release",
                              "members": [{"machine_id": "mach_p", "workspace_id": "ws_1"}]}]);
        *h0.snapshot.lock().unwrap() =
            json!({"cache_epoch": "c1", "seq": "0", "revision": "5", "groups": release});

        let opts = crate::ClientOptions {
            reconnect_base: Duration::from_millis(20),
            reconnect_max: Duration::from_millis(100),
            groups_cache: Some(cache.clone()),
            ..Default::default()
        };
        let c = crate::Client::start(
            vec![
                crate::Invite::local("gw0", &p0),
                crate::Invite::local("gw1", &p1),
            ],
            opts,
        );
        // At start: the cache file's stores, cached.
        let cached = c.groups();
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().all(|s| s.state == StoreState::Cached));
        c.watch_groups();
        let wait = Duration::from_secs(5);

        // Live through hub 0; the unlisted store is gone.
        c.wait_for(wait, |c| {
            store_of(c, "mach_s")
                .filter(|s| s.revision.as_str() == "5" && s.state == StoreState::Live)
        })
        .await
        .expect("live snapshot");
        c.wait_for(wait, |c| store_of(c, "mach_gone").is_none().then_some(()))
            .await
            .expect("gone");
        // Notifications: newer replaces; older is ignored.
        h0.push
            .send(changed(
                0,
                1,
                "6",
                json!([{"id": "grp_1", "name": "Release 6", "members": []}]),
            ))
            .unwrap();
        h0.push.send(changed(0, 2, "4", json!([]))).unwrap();
        h0.push
            .send(changed(
                0,
                3,
                "7",
                json!([{"id": "grp_1", "name": "Release 7", "members": []},
                                               {"id": "grp_2", "name": "Docs", "members": []}]),
            ))
            .unwrap();
        let s = c
            .wait_for(wait, |c| {
                store_of(c, "mach_s").filter(|s| s.revision.as_str() == "7")
            })
            .await
            .expect("revision 7");
        assert_eq!(s.groups.len(), 2);
        // The cache file has it.
        c.wait_for(wait, |_| {
            load_cache(&cache)
                .get(&"mach_s".into())
                .filter(|s| s.revision.as_str() == "7")
                .map(|_| ())
        })
        .await
        .expect("cache written");
        assert!(load_cache(&cache).get(&"mach_gone".into()).is_none());
        // The projection: editable through hub 0.
        let sb = c.sidebar(&crate::sidebar::SidebarPrefs::default());
        assert_eq!(sb.groups.len(), 2);
        assert!(sb.groups.iter().all(|g| g.editable && !g.offline));
        assert_eq!(sb.group_home.as_ref().map(|m| m.as_str()), Some("mach_s"));

        // Writes go to the store over its route, with the protocol's params.
        let store = MachineId::from("mach_s");
        let id = c.groups_create(&store, " Ops ", &[]).await.unwrap();
        assert!(id.as_str().starts_with("grp_") && id.as_str().len() == 30);
        let ws = GroupMember {
            machine_id: "mach_p".into(),
            workspace_id: "ws_1".into(),
        };
        c.groups_add_member(&store, &id, &ws).await.unwrap();
        let e = c
            .groups_rename(&store, &"grp_missing".into(), "X")
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::GroupNotFound);
        let e = c.groups_rename(&store, &id, " ").await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::InvalidName, "refused before sending");
        assert_eq!(
            store_of(&c, "mach_s").unwrap().revision.as_str(),
            "7",
            "a write changes nothing here"
        );
        let mut requests = Vec::new();
        while let Ok((i, v)) = seen.try_recv() {
            requests.push((i, v));
        }
        let groups_requests: Vec<(usize, &str, &Value)> = requests
            .iter()
            .filter(|(_, v)| {
                v["method"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("groups."))
            })
            .map(|(i, v)| (*i, v["method"].as_str().unwrap(), &v["params"]))
            .collect();
        assert_eq!(
            groups_requests,
            [
                (0, "groups.watch", &json!({"machine_id": "mach_s"})),
                (
                    0,
                    "groups.create",
                    &json!({"machine_id": "mach_s", "group_id": id, "name": "Ops"})
                ),
                (
                    0,
                    "groups.add_member",
                    &json!({"machine_id": "mach_s", "group_id": id,
                                                 "member": {"machine_id": "mach_p", "workspace_id": "ws_1"}})
                ),
                (
                    0,
                    "groups.rename",
                    &json!({"machine_id": "mach_s", "group_id": "grp_missing", "name": "X"})
                ),
            ],
            "one watch, of the machine that speaks groups, on the selected route"
        );

        // Hub 0 goes: the route moves to hub 1, which is watched again; the
        // store stays live, not editable (hub 1 is read-only).
        *h1.snapshot.lock().unwrap() =
            json!({"cache_epoch": "c1", "seq": "0", "revision": "9", "groups": []});
        h0.task.abort();
        let _ = h0.task.await;
        c.wait_for(wait, |c| {
            store_of(c, "mach_s").filter(|s| s.revision.as_str() == "9")
        })
        .await
        .expect("watched again on the new route");
        let mut watched_on_1 = false;
        while let Ok((i, v)) = seen.try_recv() {
            watched_on_1 |= i == 1 && v["method"] == "groups.watch";
        }
        assert!(watched_on_1);
        let s = store_of(&c, "mach_s").unwrap();
        assert_eq!(s.state, StoreState::Live);
        *h1.snapshot.lock().unwrap() = json!({"cache_epoch": "c1", "seq": "0", "revision": "10",
                                              "groups": [{"id": "grp_1", "name": "R", "members": []}]});
        h1.push
            .send(changed(
                1,
                1,
                "10",
                json!([{"id": "grp_1", "name": "R", "members": []}]),
            ))
            .unwrap();
        c.wait_for(wait, |c| {
            store_of(c, "mach_s").filter(|s| s.revision.as_str() == "10")
        })
        .await
        .expect("hub 1's notification");
        let sb = c.sidebar(&crate::sidebar::SidebarPrefs::default());
        assert!(
            !sb.groups[0].offline && !sb.groups[0].editable,
            "read-only hub"
        );

        // Hub 1 goes too: no route; the store is offline, its groups kept.
        h1.task.abort();
        let _ = h1.task.await;
        c.wait_for(wait, |c| {
            store_of(c, "mach_s").filter(|s| s.state == StoreState::Offline)
        })
        .await
        .expect("offline");
        let sb = c.sidebar(&crate::sidebar::SidebarPrefs::default());
        assert_eq!(sb.groups.len(), 1);
        assert!(sb.groups[0].offline && !sb.groups[0].editable);
        let e = c.groups_delete(&store, &"grp_1".into()).await.unwrap_err();
        assert_eq!(e.code.as_str(), NO_ROUTE);
        c.shutdown();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
