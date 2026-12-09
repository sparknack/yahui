//! The groups protocol: Workspace Groups, user-made named sets of workspaces
//! kept in one machine's source (the store) and shown as filters in the
//! sidebar (docs/01-overview/01.08-workspace-groups.md,
//! protocol/workspace-groups.md).
//!
//! Every request carries the `machine_id` of the store and is routed by it
//! like `catalog.get`. `groups.watch` answers the store's whole list and then
//! sends the whole list again (`groups.changed` in `watch.event`) after every
//! change. The five writes answer the revision their change produced; the
//! client shows the change only when the snapshot arrives.
//!
//! Errors are [`crate::ApiError`]s: `group_not_found`, `group_exists`,
//! `invalid_name`, and the shared `resource_limit` (`details.limit`:
//! [`LIMIT_GROUPS`] or [`LIMIT_MEMBERS`], `details.max`), `forbidden`,
//! `runtime_offline`, `protocol_unavailable`.

use crate::error::{ApiError, ApiErrorCode, Retry};
use crate::ids::{MachineId, Revision, Seq, WatchId, WorkspaceId};
use crate::macros::id_type;
use serde::{Deserialize, Serialize};

pub use crate::version::{GROUPS, GROUPS_VERSION};

id_type! {
    /// A Workspace Group, unique within its store: `grp_` and 26 lowercase
    /// Crockford base32 characters of 128 random bits ([`new_group_id`]).
    /// A client tells groups apart by `(store machine_id, id)`.
    GroupId,
}

pub const GROUPS_WATCH: &str = "groups.watch";
pub const GROUPS_CREATE: &str = "groups.create";
pub const GROUPS_RENAME: &str = "groups.rename";
pub const GROUPS_DELETE: &str = "groups.delete";
pub const GROUPS_ADD_MEMBER: &str = "groups.add_member";
pub const GROUPS_REMOVE_MEMBER: &str = "groups.remove_member";
/// `watch.event` type of a store's new list (data: [`GroupsChanged`]).
pub const GROUPS_CHANGED: &str = "groups.changed";

/// Every request method of the protocol.
pub const GROUPS_METHODS: [&str; 6] = [
    GROUPS_WATCH,
    GROUPS_CREATE,
    GROUPS_RENAME,
    GROUPS_DELETE,
    GROUPS_ADD_MEMBER,
    GROUPS_REMOVE_MEMBER,
];

/// The methods that change a store: control devices only.
pub const GROUPS_WRITE_METHODS: [&str; 5] = [
    GROUPS_CREATE,
    GROUPS_RENAME,
    GROUPS_DELETE,
    GROUPS_ADD_MEMBER,
    GROUPS_REMOVE_MEMBER,
];

/// Groups one store holds at most.
pub const MAX_GROUPS: usize = 64;
/// Members one group holds at most.
pub const MAX_MEMBERS: usize = 1000;
/// Longest name, in Unicode scalar values after trimming.
pub const NAME_MAX_CHARS: usize = 64;
/// `details.limit` of `resource_limit` when the store is full.
pub const LIMIT_GROUPS: &str = "groups";
/// `details.limit` of `resource_limit` when the group is full.
pub const LIMIT_MEMBERS: &str = "members";

/// A workspace in a group. `machine_id` is the workspace's machine, not the
/// store's; the source does not check either id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupMember {
    pub machine_id: MachineId,
    pub workspace_id: WorkspaceId,
}

/// One group. `members` is a set; its order is the order of adding and has
/// no meaning (clients show members in the sidebar's order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceGroup {
    pub id: GroupId,
    pub name: String,
    #[serde(default)]
    pub members: Vec<GroupMember>,
}

/// `groups.watch` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsWatchParams {
    /// The store.
    pub machine_id: MachineId,
}

/// `groups.create` params. The client makes `group_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsCreateParams {
    pub machine_id: MachineId,
    pub group_id: GroupId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<GroupMember>,
}

/// `groups.rename` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsRenameParams {
    pub machine_id: MachineId,
    pub group_id: GroupId,
    pub name: String,
}

/// `groups.delete` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsDeleteParams {
    pub machine_id: MachineId,
    pub group_id: GroupId,
}

/// `groups.add_member` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsAddMemberParams {
    pub machine_id: MachineId,
    pub group_id: GroupId,
    pub member: GroupMember,
}

/// `groups.remove_member` params: a list, so removing every closed member
/// is one change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsRemoveMemberParams {
    pub machine_id: MachineId,
    pub group_id: GroupId,
    pub members: Vec<GroupMember>,
}

/// `groups.watch` result: the store's list now at `seq = "0"`; then
/// [`GroupsChanged`] after every change until `watch.close` or `watch.closed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub revision: Revision,
    /// In the order of creation.
    pub groups: Vec<WorkspaceGroup>,
}

/// `groups.changed` data: the store's complete list. A client replaces what
/// it holds for the store when `revision` is newer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsChanged {
    pub revision: Revision,
    pub groups: Vec<WorkspaceGroup>,
}

/// Result of the five writes: the revision the change produced (the current
/// one when the write changed nothing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsWriteResult {
    pub revision: Revision,
}

/// Checks a group name and returns it trimmed: 1 to [`NAME_MAX_CHARS`]
/// Unicode scalar values after trimming white space, no control characters.
/// Fails with `invalid_name` (`retry: user_action`).
pub fn validate_name(name: &str) -> Result<String, ApiError> {
    let t = name.trim();
    let invalid = |why: &str| ApiError::new(ApiErrorCode::InvalidName, why, Retry::UserAction);
    if t.is_empty() {
        return Err(invalid("the name is empty"));
    }
    if t.chars().count() > NAME_MAX_CHARS {
        return Err(invalid("the name is longer than 64 characters"));
    }
    if t.chars().any(char::is_control) {
        return Err(invalid("the name contains a control character"));
    }
    Ok(t.to_owned())
}

/// The `resource_limit` error of a full store ([`LIMIT_GROUPS`], max
/// [`MAX_GROUPS`]) or a full group ([`LIMIT_MEMBERS`], max [`MAX_MEMBERS`]).
pub fn limit_error(limit: &str) -> ApiError {
    let (max, message) = if limit == LIMIT_MEMBERS {
        (MAX_MEMBERS, "the group holds the most workspaces it can")
    } else {
        (MAX_GROUPS, "the machine holds the most groups it can")
    };
    let mut details = serde_json::Map::new();
    details.insert("limit".into(), limit.into());
    details.insert("max".into(), max.into());
    ApiError::new(ApiErrorCode::ResourceLimit, message, Retry::UserAction).with_details(details)
}

const CROCKFORD_LOWER: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A group id from 128 bits: `grp_` and 26 lowercase Crockford base32
/// characters.
pub fn group_id_from_bytes(bytes: [u8; 16]) -> GroupId {
    let mut out = String::with_capacity(30);
    out.push_str("grp_");
    let mut acc: u32 = 0;
    let mut bits = 0;
    for b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(CROCKFORD_LOWER[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(CROCKFORD_LOWER[((acc << (5 - bits)) & 31) as usize] as char);
    }
    GroupId(out)
}

/// A new group id of 128 random bits.
pub fn new_group_id() -> GroupId {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS randomness");
    group_id_from_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::WatchEvent;
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: Value) -> T {
        let t: T = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap(), v);
        t
    }

    fn release() -> Value {
        json!({"id": "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e", "name": "Release",
               "members": [{"machine_id": "mach_a", "workspace_id": "ws_7k2"},
                           {"machine_id": "mach_b", "workspace_id": "ws_91c"}]})
    }

    #[test]
    fn group_matches_the_protocol_example() {
        let g: WorkspaceGroup = round_trip(release());
        assert_eq!(g.id.as_str(), "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e");
        assert_eq!(g.name, "Release");
        assert_eq!(
            g.members[1],
            GroupMember {
                machine_id: "mach_b".into(),
                workspace_id: "ws_91c".into()
            }
        );
        // An unknown field is ignored; missing members read as none.
        let g: WorkspaceGroup =
            serde_json::from_value(json!({"id": "grp_x", "name": "A", "color": "red"})).unwrap();
        assert!(g.members.is_empty());
    }

    #[test]
    fn params_of_every_method_round_trip() {
        let w: GroupsWatchParams = round_trip(json!({"machine_id": "mach_a"}));
        assert_eq!(w.machine_id.as_str(), "mach_a");
        let c: GroupsCreateParams = round_trip(json!({"machine_id": "mach_a",
            "group_id": "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e", "name": "Release",
            "members": [{"machine_id": "mach_b", "workspace_id": "ws_91c"}]}));
        assert_eq!(c.members.len(), 1);
        // `members` is optional and left out when empty.
        let c: GroupsCreateParams = round_trip(json!({"machine_id": "mach_a",
            "group_id": "grp_x", "name": "Release"}));
        assert!(c.members.is_empty());
        let _: GroupsRenameParams = round_trip(json!({"machine_id": "mach_a",
            "group_id": "grp_x", "name": "Frontend"}));
        let _: GroupsDeleteParams =
            round_trip(json!({"machine_id": "mach_a", "group_id": "grp_x"}));
        let a: GroupsAddMemberParams = round_trip(json!({"machine_id": "mach_a",
            "group_id": "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e",
            "member": {"machine_id": "mach_b", "workspace_id": "ws_91c"}}));
        assert_eq!(a.member.workspace_id.as_str(), "ws_91c");
        let r: GroupsRemoveMemberParams = round_trip(json!({"machine_id": "mach_a",
            "group_id": "grp_x",
            "members": [{"machine_id": "mach_a", "workspace_id": "ws_7k2"},
                        {"machine_id": "mach_b", "workspace_id": "ws_91c"}]}));
        assert_eq!(r.members.len(), 2);
    }

    #[test]
    fn results_and_notification_round_trip() {
        let w: GroupsWatchResult = round_trip(json!({"watch_id": "w3", "cache_epoch": "c1",
            "seq": "0", "revision": "11", "groups": [release()]}));
        assert_eq!(w.revision.as_str(), "11");
        assert_eq!(w.groups[0].members.len(), 2);
        let r: GroupsWriteResult = round_trip(json!({"revision": "12"}));
        assert_eq!(r.revision.to_u64(), Some(12));
        // A revision is a decimal string.
        assert!(serde_json::from_value::<GroupsWriteResult>(json!({"revision": 12})).is_err());

        // The notification of protocol/workspace-groups.md's example.
        let params = json!({"watch_id": "w3", "cache_epoch": "c1", "seq": "4",
            "type": "groups.changed", "data": {"revision": "12", "groups": [release()]}});
        let ev: WatchEvent<GroupsChanged> = serde_json::from_value(params.clone()).unwrap();
        assert_eq!(ev.r#type, GROUPS_CHANGED);
        assert_eq!(ev.data.revision.as_str(), "12");
        assert_eq!(ev.data.groups[0].name, "Release");
        assert_eq!(serde_json::to_value(&ev).unwrap(), params);
    }

    #[test]
    fn method_lists() {
        assert_eq!(GROUPS, "groups");
        assert_eq!(GROUPS_VERSION, 1);
        assert_eq!(
            GROUPS_METHODS,
            [
                "groups.watch",
                "groups.create",
                "groups.rename",
                "groups.delete",
                "groups.add_member",
                "groups.remove_member"
            ]
        );
        assert!(!GROUPS_WRITE_METHODS.contains(&GROUPS_WATCH));
        for m in GROUPS_WRITE_METHODS {
            assert!(GROUPS_METHODS.contains(&m));
        }
        assert_eq!(GROUPS_WRITE_METHODS.len(), GROUPS_METHODS.len() - 1);
        assert_eq!(GROUPS_CHANGED, "groups.changed");
        assert_eq!(
            crate::version::supported_ranges()[GROUPS],
            crate::version::VersionRange::new(1, 1)
        );
    }

    #[test]
    fn reason_codes_encode() {
        for (code, wire) in [
            (ApiErrorCode::GroupNotFound, "group_not_found"),
            (ApiErrorCode::GroupExists, "group_exists"),
            (ApiErrorCode::InvalidName, "invalid_name"),
        ] {
            assert_eq!(serde_json::to_value(&code).unwrap(), json!(wire));
            assert_eq!(ApiErrorCode::from(wire), code);
        }
        let e = limit_error(LIMIT_MEMBERS);
        assert_eq!(
            serde_json::to_value(&e).unwrap()["details"],
            json!({"limit": "members", "max": 1000})
        );
        assert_eq!(e.code, ApiErrorCode::ResourceLimit);
        assert_eq!(e.retry, Retry::UserAction);
        assert_eq!(limit_error(LIMIT_GROUPS).details.unwrap()["max"], json!(64));
    }

    #[test]
    fn names() {
        let bad = |n: &str| {
            let e = validate_name(n).unwrap_err();
            assert_eq!(e.code, ApiErrorCode::InvalidName, "{n:?}");
            assert_eq!(e.retry, Retry::UserAction);
        };
        bad("");
        bad("   ");
        bad("\t\n");
        bad("a\nb");
        bad("a\u{7}b");
        bad(&"x".repeat(65));
        assert_eq!(validate_name("  Release ").unwrap(), "Release");
        assert_eq!(validate_name(&"x".repeat(64)).unwrap(), "x".repeat(64));
        // Spaces around do not count toward the length.
        assert_eq!(
            validate_name(&format!(" {} ", "x".repeat(64))).unwrap(),
            "x".repeat(64)
        );
        // Counted in Unicode scalar values, not bytes: 64 emoji pass, 65 do not.
        let rocket = "\u{1F680}";
        assert!(validate_name(&rocket.repeat(64)).is_ok());
        bad(&rocket.repeat(65));
        // A flag is two scalar values.
        let flag = "\u{1F1F8}\u{1F1EC}";
        assert!(validate_name(&flag.repeat(32)).is_ok());
        bad(&format!("{}x", flag.repeat(32)));
        assert_eq!(validate_name("Café 发布").unwrap(), "Café 发布");
    }

    #[test]
    fn group_ids() {
        assert_eq!(
            group_id_from_bytes([0; 16]).as_str(),
            format!("grp_{}", "0".repeat(26))
        );
        assert_eq!(
            group_id_from_bytes([0xff; 16]).as_str(),
            format!("grp_{}w", "z".repeat(25))
        );
        let a = new_group_id();
        let b = new_group_id();
        assert_ne!(a, b);
        for id in [&a, &b] {
            let s = id.as_str();
            assert_eq!(s.len(), 30);
            let rest = s.strip_prefix("grp_").unwrap();
            assert!(rest.bytes().all(|c| CROCKFORD_LOWER.contains(&c)), "{s}");
        }
    }
}
