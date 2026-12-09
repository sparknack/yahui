//! Workspace Groups (docs/01-overview/01.08-workspace-groups.md,
//! protocol/workspace-groups.md): the five writes of `yahui_client`, each
//! to the group's store machine. None changes what the sidebar shows: the
//! store's next snapshot does (`ClientEvent::GroupsChanged`, then
//! `SidebarModel.update`).

use crate::client::YahuiClient;
use crate::error::FfiError;
use std::sync::Arc;
use yahui_protocol::groups::{GroupId, GroupMember};
use yahui_protocol::{ApiError, MachineId, WorkspaceId};

/// A workspace in a group: the workspace's machine (not the store's) and
/// its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct GroupMemberRecord {
    pub machine_id: String,
    pub workspace_id: String,
}

impl From<GroupMember> for GroupMemberRecord {
    fn from(m: GroupMember) -> Self {
        GroupMemberRecord {
            machine_id: m.machine_id.0,
            workspace_id: m.workspace_id.0,
        }
    }
}

impl From<GroupMemberRecord> for GroupMember {
    fn from(m: GroupMemberRecord) -> Self {
        GroupMember {
            machine_id: MachineId::from(m.machine_id),
            workspace_id: WorkspaceId::from(m.workspace_id),
        }
    }
}

/// A refused or failed group write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum GroupsWriteError {
    /// `code`: the protocol's reason code (`group_not_found`,
    /// `group_exists`, `invalid_name`, `resource_limit`, `forbidden`,
    /// `runtime_offline`, `protocol_unavailable`), the library's
    /// `no_route`, or `internal` / `shutdown`. An open vocabulary: compare
    /// as strings. `limit` and `max`: `resource_limit`'s `details.limit`
    /// (`groups` or `members`) and `details.max`.
    #[error("{code}: {message}")]
    Failed {
        code: String,
        message: String,
        /// The protocol's retry hint (`safe`, `user_action`, `never`, …).
        retry: Option<String>,
        limit: Option<String>,
        max: Option<u32>,
    },
}

impl From<ApiError> for GroupsWriteError {
    fn from(e: ApiError) -> Self {
        let detail = |k: &str| e.details.as_ref().and_then(|d| d.get(k));
        let limit = detail("limit").and_then(|v| v.as_str()).map(str::to_owned);
        let max = detail("max")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok());
        GroupsWriteError::Failed {
            code: e.code.as_str().to_owned(),
            message: e.message,
            retry: Some(e.retry.as_str().to_owned()),
            limit,
            max,
        }
    }
}

impl From<FfiError> for GroupsWriteError {
    fn from(e: FfiError) -> Self {
        let code = match e {
            FfiError::Shutdown => "shutdown",
            _ => "internal",
        };
        GroupsWriteError::Failed {
            code: code.into(),
            message: e.to_string(),
            retry: None,
            limit: None,
            max: None,
        }
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Makes a group named `name` holding `members` on store machine
    /// `store` and returns its new id (made here).
    pub async fn groups_create(
        self: Arc<Self>,
        store: String,
        name: String,
        members: Vec<GroupMemberRecord>,
    ) -> Result<String, GroupsWriteError> {
        let c = self.inner_client().clone();
        let members: Vec<GroupMember> = members.into_iter().map(Into::into).collect();
        let r = self
            .rt()
            .run(async move {
                c.groups_create(&MachineId::from(store), &name, &members)
                    .await
            })
            .await??;
        Ok(r.0)
    }

    /// Renames group `group_id` of `store`.
    pub async fn groups_rename(
        self: Arc<Self>,
        store: String,
        group_id: String,
        name: String,
    ) -> Result<(), GroupsWriteError> {
        let c = self.inner_client().clone();
        self.rt()
            .run(async move {
                c.groups_rename(&MachineId::from(store), &GroupId::from(group_id), &name)
                    .await
            })
            .await??;
        Ok(())
    }

    /// Deletes group `group_id` of `store` (its members' workspaces are not
    /// touched).
    pub async fn groups_delete(
        self: Arc<Self>,
        store: String,
        group_id: String,
    ) -> Result<(), GroupsWriteError> {
        let c = self.inner_client().clone();
        self.rt()
            .run(async move {
                c.groups_delete(&MachineId::from(store), &GroupId::from(group_id))
                    .await
            })
            .await??;
        Ok(())
    }

    /// Adds workspace `member` to group `group_id` of `store`.
    pub async fn groups_add_member(
        self: Arc<Self>,
        store: String,
        group_id: String,
        member: GroupMemberRecord,
    ) -> Result<(), GroupsWriteError> {
        let c = self.inner_client().clone();
        self.rt()
            .run(async move {
                c.groups_add_member(
                    &MachineId::from(store),
                    &GroupId::from(group_id),
                    &member.into(),
                )
                .await
            })
            .await??;
        Ok(())
    }

    /// Removes `members` from group `group_id` of `store` in one change.
    pub async fn groups_remove_members(
        self: Arc<Self>,
        store: String,
        group_id: String,
        members: Vec<GroupMemberRecord>,
    ) -> Result<(), GroupsWriteError> {
        let c = self.inner_client().clone();
        let members: Vec<GroupMember> = members.into_iter().map(Into::into).collect();
        self.rt()
            .run(async move {
                c.groups_remove_members(&MachineId::from(store), &GroupId::from(group_id), &members)
                    .await
            })
            .await??;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use yahui_protocol::error::Retry;

    #[test]
    fn member_round_trip() {
        let m = GroupMember {
            machine_id: MachineId::from("mach_b"),
            workspace_id: WorkspaceId::from("ws_91c"),
        };
        let r = GroupMemberRecord::from(m.clone());
        assert_eq!(
            r,
            GroupMemberRecord {
                machine_id: "mach_b".into(),
                workspace_id: "ws_91c".into()
            }
        );
        assert_eq!(GroupMember::from(r), m);
    }

    #[test]
    fn resource_limit_carries_limit_and_max() {
        let mut e = ApiError::new("resource_limit", "full", Retry::UserAction);
        e.details = json!({"limit": "members", "max": 1000})
            .as_object()
            .cloned();
        assert_eq!(
            GroupsWriteError::from(e),
            GroupsWriteError::Failed {
                code: "resource_limit".into(),
                message: "full".into(),
                retry: Some("user_action".into()),
                limit: Some("members".into()),
                max: Some(1000),
            }
        );
    }

    #[test]
    fn reason_codes_pass_through() {
        for code in ["no_route", "invalid_name", "group_not_found", "forbidden"] {
            let GroupsWriteError::Failed {
                code: c,
                limit,
                max,
                ..
            } = GroupsWriteError::from(ApiError::new(code, "x", Retry::Never));
            assert_eq!(c, code);
            assert_eq!((limit, max), (None, None));
        }
    }

    #[test]
    fn shutdown_is_its_own_code() {
        let GroupsWriteError::Failed { code, .. } = GroupsWriteError::from(FfiError::Shutdown);
        assert_eq!(code, "shutdown");
    }
}
