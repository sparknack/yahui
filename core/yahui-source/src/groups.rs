//! The machine's Workspace Groups store (`groups.*`,
//! protocol/workspace-groups.md, docs/01-overview/01.08-workspace-groups.md).
//!
//! The store lives in the state store (`<state-dir>/groups.json`, 0600,
//! written atomically), never in the cache: clearing the cache keeps it,
//! losing the state store loses it. The file holds:
//!
//! ```jsonc
//! {"epoch": "g_…", "revision": "12", "groups": [WorkspaceGroup, …]}
//! ```
//!
//! - `epoch` names this store. It is made with the store and stays across
//!   restarts; it is the `cache_epoch` of every `groups.watch` and
//!   `groups.changed`. A client compares revisions only within one epoch: a
//!   store made anew (the state store was lost) starts again at revision 0
//!   under another epoch.
//! - `revision` grows by one with every change and not on a write that
//!   changes nothing.
//!
//! Writes are serialized (one lock over compute, file write and
//! broadcast). After each change every watcher, on every connection, gets
//! the complete list (`groups.changed`), in revision order.

use crate::engine::WatchQueue;
use crate::store::{random_token, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tracing::{info, warn};
use yahui_protocol::groups::{
    limit_error, validate_name, GroupId, GroupMember, GroupsChanged, GroupsWatchResult,
    WorkspaceGroup, GROUPS_CHANGED, LIMIT_GROUPS, LIMIT_MEMBERS, MAX_GROUPS, MAX_MEMBERS,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry, Revision, WatchId};

/// The store's file name in the state directory.
pub const FILE_NAME: &str = "groups.json";

/// One change asked of the store (the five write methods).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupOp {
    Create {
        group_id: GroupId,
        name: String,
        members: Vec<GroupMember>,
    },
    Rename {
        group_id: GroupId,
        name: String,
    },
    Delete {
        group_id: GroupId,
    },
    AddMember {
        group_id: GroupId,
        member: GroupMember,
    },
    RemoveMembers {
        group_id: GroupId,
        members: Vec<GroupMember>,
    },
}

#[derive(Serialize, Deserialize)]
struct Stored {
    epoch: String,
    revision: Revision,
    groups: Vec<WorkspaceGroup>,
}

struct Inner {
    epoch: String,
    revision: u64,
    groups: Vec<WorkspaceGroup>,
    watchers: Vec<Arc<WatchQueue>>,
}

/// The store. `path: None` keeps it in memory only (tests).
pub struct GroupStore {
    path: Option<PathBuf>,
    queue_bytes: usize,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for GroupStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupStore").field("path", &self.path).finish()
    }
}

fn invalid(msg: impl Into<String>) -> ApiError {
    ApiError::new(
        ApiErrorCode::Unknown("invalid_params".into()),
        msg,
        Retry::Never,
    )
}

fn not_found(id: &GroupId) -> ApiError {
    ApiError::new(
        ApiErrorCode::GroupNotFound,
        format!("no group {id} on this machine"),
        Retry::Never,
    )
}

/// `grp_` and 26 lowercase Crockford base32 characters.
fn valid_group_id(id: &GroupId) -> bool {
    const CROCKFORD_LOWER: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";
    id.as_str()
        .strip_prefix("grp_")
        .is_some_and(|r| r.len() == 26 && r.bytes().all(|c| CROCKFORD_LOWER.contains(&c)))
}

/// Members without repeats, in their first order.
fn dedup(members: Vec<GroupMember>) -> Vec<GroupMember> {
    let mut out: Vec<GroupMember> = Vec::with_capacity(members.len());
    for m in members {
        if !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Applies `op` to `groups`; returns whether anything changed.
fn apply(groups: &mut Vec<WorkspaceGroup>, op: GroupOp) -> Result<bool, ApiError> {
    let find = |groups: &[WorkspaceGroup], id: &GroupId| groups.iter().position(|g| &g.id == id);
    match op {
        GroupOp::Create {
            group_id,
            name,
            members,
        } => {
            if !valid_group_id(&group_id) {
                return Err(invalid(
                    "group_id must be grp_ and 26 lowercase Crockford base32 characters",
                ));
            }
            let name = validate_name(&name)?;
            if let Some(i) = find(groups, &group_id) {
                return if groups[i].name == name {
                    Ok(false)
                } else {
                    Err(ApiError::new(
                        ApiErrorCode::GroupExists,
                        format!("group {group_id} exists with another name"),
                        Retry::Never,
                    ))
                };
            }
            if groups.len() >= MAX_GROUPS {
                return Err(limit_error(LIMIT_GROUPS));
            }
            let members = dedup(members);
            if members.len() > MAX_MEMBERS {
                return Err(limit_error(LIMIT_MEMBERS));
            }
            groups.push(WorkspaceGroup {
                id: group_id,
                name,
                members,
            });
            Ok(true)
        }
        GroupOp::Rename { group_id, name } => {
            let name = validate_name(&name)?;
            let i = find(groups, &group_id).ok_or_else(|| not_found(&group_id))?;
            if groups[i].name == name {
                return Ok(false);
            }
            groups[i].name = name;
            Ok(true)
        }
        GroupOp::Delete { group_id } => match find(groups, &group_id) {
            Some(i) => {
                groups.remove(i);
                Ok(true)
            }
            None => Ok(false),
        },
        GroupOp::AddMember { group_id, member } => {
            let i = find(groups, &group_id).ok_or_else(|| not_found(&group_id))?;
            let g = &mut groups[i];
            if g.members.contains(&member) {
                return Ok(false);
            }
            if g.members.len() >= MAX_MEMBERS {
                return Err(limit_error(LIMIT_MEMBERS));
            }
            g.members.push(member);
            Ok(true)
        }
        GroupOp::RemoveMembers { group_id, members } => {
            let i = find(groups, &group_id).ok_or_else(|| not_found(&group_id))?;
            let g = &mut groups[i];
            let before = g.members.len();
            g.members.retain(|m| !members.contains(m));
            Ok(g.members.len() != before)
        }
    }
}

/// Reads the store file. A missing file is an empty store with a new
/// epoch. A file that cannot be read or parsed is set aside as
/// `groups.json.bad` (so the next write does not destroy it) and the store
/// starts empty.
fn load(path: &Path) -> (String, u64, Vec<WorkspaceGroup>) {
    let fresh = || (random_token("g"), 0, Vec::new());
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return fresh(),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "groups store unreadable; starting empty");
            set_aside(path);
            return fresh();
        }
    };
    match serde_json::from_slice::<Stored>(&bytes) {
        Ok(s) if s.revision.to_u64().is_some() && !s.epoch.is_empty() => {
            let rev = s.revision.to_u64().unwrap_or(0);
            (s.epoch, rev, s.groups)
        }
        _ => {
            warn!(path = %path.display(), "groups store is not valid; starting empty");
            set_aside(path);
            fresh()
        }
    }
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    if let Err(e) = std::fs::rename(path, &bad) {
        warn!(path = %path.display(), error = %e, "could not set the groups store aside");
    }
}

impl GroupStore {
    /// Opens the store at `path` (`None`: memory only). `queue_bytes` bounds
    /// each watch's queue, as for catalog watches.
    pub fn open(path: Option<PathBuf>, queue_bytes: usize) -> GroupStore {
        let (epoch, revision, groups) = match &path {
            Some(p) => load(p),
            None => (random_token("g"), 0, Vec::new()),
        };
        if let Some(p) = &path {
            info!(path = %p.display(), groups = groups.len(), revision, "groups store opened");
        }
        GroupStore {
            path,
            queue_bytes,
            inner: Mutex::new(Inner {
                epoch,
                revision,
                groups,
                watchers: Vec::new(),
            }),
        }
    }

    /// The store's epoch (`cache_epoch` of its watches).
    pub fn epoch(&self) -> String {
        self.inner.lock().unwrap().epoch.clone()
    }

    /// The current revision and list.
    pub fn snapshot(&self) -> (Revision, Vec<WorkspaceGroup>) {
        let st = self.inner.lock().unwrap();
        (st.revision.into(), st.groups.clone())
    }

    /// `groups.watch`: the list now (`seq` 0) and the queue its
    /// `groups.changed` events go through. Taken under the write lock, so
    /// no change falls between the answer and the first event.
    pub fn watch(&self, watch_id: WatchId, conn: Arc<Notify>) -> (GroupsWatchResult, Arc<WatchQueue>) {
        let mut st = self.inner.lock().unwrap();
        let q = Arc::new(WatchQueue::new(
            watch_id.clone(),
            st.epoch.clone(),
            self.queue_bytes,
            conn,
        ));
        st.watchers.retain(|w| !w.is_closed());
        st.watchers.push(q.clone());
        (
            GroupsWatchResult {
                watch_id,
                cache_epoch: st.epoch.clone(),
                seq: 0.into(),
                revision: st.revision.into(),
                groups: st.groups.clone(),
            },
            q,
        )
    }

    /// Applies one write. Answers the revision the change produced, or the
    /// current one when it changed nothing (no file write, no event). The
    /// file is written before memory changes: a failed write changes
    /// nothing. Blocking (file I/O): call it off the async workers.
    pub fn write(&self, op: GroupOp) -> Result<Revision, ApiError> {
        let mut st = self.inner.lock().unwrap();
        let mut groups = st.groups.clone();
        if !apply(&mut groups, op)? {
            return Ok(st.revision.into());
        }
        let revision = st.revision + 1;
        if let Some(p) = &self.path {
            let stored = Stored {
                epoch: st.epoch.clone(),
                revision: revision.into(),
                groups,
            };
            let bytes = serde_json::to_vec(&stored).expect("groups serialize");
            if let Err(e) = write_atomic(p, &bytes) {
                warn!(error = %e, "groups store write failed");
                return Err(ApiError::new(
                    ApiErrorCode::Unknown("io_error".into()),
                    "the groups store could not be written",
                    Retry::Safe,
                ));
            }
            groups = stored.groups;
        }
        st.revision = revision;
        st.groups = groups;
        let data: Arc<RawValue> = Arc::from(
            serde_json::value::to_raw_value(&GroupsChanged {
                revision: revision.into(),
                groups: st.groups.clone(),
            })
            .expect("groups serialize"),
        );
        st.watchers.retain(|q| q.push(GROUPS_CHANGED, &data));
        Ok(revision.into())
    }

    /// Watchers still open (tests).
    pub fn watcher_count(&self) -> usize {
        let mut st = self.inner.lock().unwrap();
        st.watchers.retain(|w| !w.is_closed());
        st.watchers.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use yahui_protocol::groups::group_id_from_bytes;
    use yahui_protocol::MachineId;

    fn gid(n: u8) -> GroupId {
        group_id_from_bytes([n; 16])
    }

    fn m(machine: &str, ws: &str) -> GroupMember {
        GroupMember {
            machine_id: MachineId::from(machine),
            workspace_id: ws.into(),
        }
    }

    fn create(n: u8, name: &str) -> GroupOp {
        GroupOp::Create {
            group_id: gid(n),
            name: name.into(),
            members: vec![],
        }
    }

    fn code(e: ApiError) -> String {
        e.code.as_str().to_owned()
    }

    fn rev(s: &GroupStore) -> u64 {
        s.snapshot().0.to_u64().unwrap()
    }

    #[test]
    fn create_rename_add_remove_delete_each_bump_the_revision_by_one() {
        let s = GroupStore::open(None, 1 << 20);
        assert_eq!(rev(&s), 0);
        assert_eq!(s.write(GroupOp::Create {
            group_id: gid(1),
            name: "  Release ".into(),
            members: vec![m("mach_a", "ws_1"), m("mach_a", "ws_1"), m("mach_b", "ws_2")],
        }).unwrap().as_str(), "1");
        let (_, g) = s.snapshot();
        assert_eq!(g[0].name, "Release", "trimmed");
        assert_eq!(g[0].members, vec![m("mach_a", "ws_1"), m("mach_b", "ws_2")], "a set");
        assert_eq!(s.write(GroupOp::Rename { group_id: gid(1), name: "Ship".into() }).unwrap().as_str(), "2");
        assert_eq!(s.write(GroupOp::AddMember { group_id: gid(1), member: m("mach_c", "ws_3") }).unwrap().as_str(), "3");
        assert_eq!(
            s.write(GroupOp::RemoveMembers { group_id: gid(1), members: vec![m("mach_a", "ws_1"), m("mach_c", "ws_3")] }).unwrap().as_str(),
            "4"
        );
        let (_, g) = s.snapshot();
        assert_eq!(g[0].name, "Ship");
        assert_eq!(g[0].members, vec![m("mach_b", "ws_2")]);
        s.write(create(2, "Second")).unwrap();
        assert_eq!(s.write(GroupOp::Delete { group_id: gid(1) }).unwrap().as_str(), "6");
        let (_, g) = s.snapshot();
        assert_eq!(g.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Second"]);
    }

    #[test]
    fn repeated_writes_succeed_without_a_change() {
        let s = GroupStore::open(None, 1 << 20);
        s.write(create(1, "Release")).unwrap();
        s.write(GroupOp::AddMember { group_id: gid(1), member: m("mach_a", "ws_1") }).unwrap();
        assert_eq!(rev(&s), 2);
        let same = [
            // The same create (members ignored), even with spaces around.
            GroupOp::Create { group_id: gid(1), name: " Release".into(), members: vec![m("mach_x", "ws_x")] },
            GroupOp::Rename { group_id: gid(1), name: "Release".into() },
            GroupOp::AddMember { group_id: gid(1), member: m("mach_a", "ws_1") },
            GroupOp::RemoveMembers { group_id: gid(1), members: vec![m("mach_a", "ws_9")] },
            GroupOp::RemoveMembers { group_id: gid(1), members: vec![] },
            GroupOp::Delete { group_id: gid(7) },
        ];
        for op in same {
            assert_eq!(s.write(op.clone()).unwrap().as_str(), "2", "{op:?}");
        }
        assert_eq!(s.snapshot().1[0].members, vec![m("mach_a", "ws_1")]);
        // Delete twice: the second changes nothing.
        assert_eq!(s.write(GroupOp::Delete { group_id: gid(1) }).unwrap().as_str(), "3");
        assert_eq!(s.write(GroupOp::Delete { group_id: gid(1) }).unwrap().as_str(), "3");
    }

    #[test]
    fn group_exists_and_group_not_found() {
        let s = GroupStore::open(None, 1 << 20);
        s.write(create(1, "Release")).unwrap();
        assert_eq!(code(s.write(create(1, "Other")).unwrap_err()), "group_exists");
        for op in [
            GroupOp::Rename { group_id: gid(2), name: "X".into() },
            GroupOp::AddMember { group_id: gid(2), member: m("mach_a", "ws_1") },
            GroupOp::RemoveMembers { group_id: gid(2), members: vec![m("mach_a", "ws_1")] },
        ] {
            let e = s.write(op.clone()).unwrap_err();
            assert_eq!(e.retry, Retry::Never);
            assert_eq!(code(e), "group_not_found", "{op:?}");
        }
        assert_eq!(rev(&s), 1, "refusals change nothing");
    }

    #[test]
    fn names_and_ids_are_checked() {
        let s = GroupStore::open(None, 1 << 20);
        for bad in ["", "   ", "a\nb", &"x".repeat(65)] {
            let e = s.write(create(1, bad)).unwrap_err();
            assert_eq!(e.retry, Retry::UserAction);
            assert_eq!(code(e), "invalid_name", "{bad:?}");
        }
        s.write(create(1, "Release")).unwrap();
        assert_eq!(code(s.write(GroupOp::Rename { group_id: gid(1), name: "\t".into() }).unwrap_err()), "invalid_name");
        for id in ["grp_short", "nope_4f7q2m9x0k3c8v1b6n5t2r7w9e", "grp_4F7Q2M9X0K3C8V1B6N5T2R7W9E", "grp_4f7q2m9x0k3c8v1b6n5t2r7w9u"] {
            let e = s.write(GroupOp::Create { group_id: id.into(), name: "A".into(), members: vec![] }).unwrap_err();
            assert_eq!(code(e), "invalid_params", "{id}");
        }
        assert_eq!(rev(&s), 1);
    }

    #[test]
    fn limits_of_groups_and_members() {
        let s = GroupStore::open(None, 1 << 20);
        for n in 0..MAX_GROUPS as u8 {
            s.write(create(n, &format!("g{n}"))).unwrap();
        }
        let e = s.write(create(200, "one more")).unwrap_err();
        assert_eq!(code(e.clone()), "resource_limit");
        assert_eq!(e.details.unwrap()["limit"], "groups");
        // Repeating an existing create is still fine when full.
        assert!(s.write(create(0, "g0")).is_ok());

        let s = GroupStore::open(None, 1 << 20);
        let many: Vec<GroupMember> = (0..MAX_MEMBERS + 1).map(|i| m("mach_a", &format!("ws_{i}"))).collect();
        let e = s
            .write(GroupOp::Create { group_id: gid(1), name: "Big".into(), members: many.clone() })
            .unwrap_err();
        assert_eq!(e.details.clone().unwrap()["limit"], "members");
        s.write(GroupOp::Create { group_id: gid(1), name: "Big".into(), members: many[..MAX_MEMBERS].to_vec() })
            .unwrap();
        let e = s.write(GroupOp::AddMember { group_id: gid(1), member: many[MAX_MEMBERS].clone() }).unwrap_err();
        assert_eq!(code(e.clone()), "resource_limit");
        assert_eq!(e.details.unwrap()["max"], 1000);
        // A member already there is still fine when full.
        assert!(s.write(GroupOp::AddMember { group_id: gid(1), member: many[0].clone() }).is_ok());
    }

    #[test]
    fn the_store_survives_a_restart_and_keeps_its_epoch() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        crate::store::ensure_private_dir(&state).unwrap();
        let cache = tmp.path().join("cache");
        crate::store::ensure_private_dir(&cache).unwrap();
        let path = state.join(FILE_NAME);
        let epoch = {
            let s = GroupStore::open(Some(path.clone()), 1 << 20);
            assert!(!path.exists(), "nothing written before the first change");
            s.write(create(1, "Release")).unwrap();
            s.write(GroupOp::AddMember { group_id: gid(1), member: m("mach_b", "ws_2") }).unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            s.epoch()
        };
        // Clearing the cache directory does not touch the store.
        std::fs::remove_dir_all(&cache).unwrap();
        let s = GroupStore::open(Some(path.clone()), 1 << 20);
        assert_eq!(s.epoch(), epoch);
        let (r, g) = s.snapshot();
        assert_eq!(r.as_str(), "2");
        assert_eq!(g[0].name, "Release");
        assert_eq!(g[0].members, vec![m("mach_b", "ws_2")]);
        assert_eq!(s.write(create(2, "Next")).unwrap().as_str(), "3", "counts on from the file");
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["revision"], "3");
        assert_eq!(v["epoch"], epoch.as_str());
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_the_store_starts_anew() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILE_NAME);
        std::fs::write(&path, b"{not json").unwrap();
        let s = GroupStore::open(Some(path.clone()), 1 << 20);
        assert_eq!(rev(&s), 0);
        assert!(s.snapshot().1.is_empty());
        assert_eq!(std::fs::read(tmp.path().join("groups.json.bad")).unwrap(), b"{not json");
        s.write(create(1, "A")).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn every_watcher_gets_each_change_in_order_and_no_ops_send_nothing() {
        let s = GroupStore::open(None, 1 << 20);
        s.write(create(1, "Release")).unwrap();
        let (r1, q1) = s.watch("gp1".into(), Arc::new(Notify::new()));
        let (r2, q2) = s.watch("gp2".into(), Arc::new(Notify::new()));
        assert_eq!(r1.revision.as_str(), "1");
        assert_eq!(r1.seq.as_str(), "0");
        assert_eq!(r1.cache_epoch, s.epoch());
        assert_eq!(r1.groups, r2.groups);
        q1.activate();
        q2.activate();
        s.write(GroupOp::Rename { group_id: gid(1), name: "Release".into() }).unwrap();
        s.write(GroupOp::Rename { group_id: gid(1), name: "Ship".into() }).unwrap();
        s.write(create(2, "Two")).unwrap();
        for q in [&q1, &q2] {
            let mut seen = vec![];
            while let (Some(ev), _) = q.pop() {
                assert_eq!(ev.r#type, GROUPS_CHANGED);
                let v: serde_json::Value = serde_json::from_slice(&q.encode(&ev)).unwrap();
                assert_eq!(v["params"]["cache_epoch"], s.epoch().as_str());
                let d: GroupsChanged = serde_json::from_value(v["params"]["data"].clone()).unwrap();
                seen.push((ev.seq, d.revision.to_string(), d.groups.len()));
            }
            assert_eq!(seen, vec![(1, "2".into(), 1), (2, "3".into(), 2)]);
        }
        // A closed watch is dropped.
        q1.cancel();
        assert_eq!(s.watcher_count(), 1);
        s.write(GroupOp::Delete { group_id: gid(2) }).unwrap();
        assert!(q1.pop().0.is_none());
        assert!(q2.pop().0.is_some());
    }
}
