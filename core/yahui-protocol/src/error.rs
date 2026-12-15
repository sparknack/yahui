//! Business errors (architecture §11.1, management commands "错误", §5.6).

use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

open_enum! {
    /// Business error code carried in `ApiError.code`. Unknown codes are kept.
    pub enum ApiErrorCode {
        Unauthorized => "unauthorized",
        Forbidden => "forbidden",
        RuntimeOffline => "runtime_offline",
        SshAuthRequired => "ssh_auth_required",
        HostKeyChanged => "host_key_changed",
        TargetStale => "target_stale",
        SessionChanged => "session_changed",
        BindingUnavailable => "binding_unavailable",
        BindingChanged => "binding_changed",
        InputBusy => "input_busy",
        RevisionConflict => "revision_conflict",
        AgentBusy => "agent_busy",
        AgentBlocked => "agent_blocked",
        DraftConflict => "draft_conflict",
        CommandNotSupported => "command_not_supported",
        TranscriptMissing => "transcript_missing",
        TranscriptPermissionDenied => "transcript_permission_denied",
        ProviderUnsupported => "provider_unsupported",
        ReaderUnavailable => "reader_unavailable",
        ResyncRequired => "resync_required",
        CursorInvalid => "cursor_invalid",
        IndexNotReady => "index_not_ready",
        IdempotencyConflict => "idempotency_conflict",
        DispatchExpired => "dispatch_expired",
        DispatchAborted => "dispatch_aborted",
        OutcomeUnknown => "outcome_unknown",
        CapabilityUnavailable => "capability_unavailable",
        /// Agent session protocol: a content reference whose version is no
        /// longer current (the body changed or the generation was reset).
        ContentStale => "content_stale",
        ResourceLimit => "resource_limit",
        // Management commands (02.06 "错误").
        LayoutConflict => "layout_conflict",
        WorktreeDirty => "worktree_dirty",
        NameTaken => "name_taken",
        /// Closing this workspace (or its last tab/pane) would close a
        /// worktree group, which the backend does only as a whole (Herdr).
        GroupCloseRequired => "group_close_required",
        // Version negotiation (§5.6).
        ProtocolUnavailable => "protocol_unavailable",
        // Terminal views (crate::terminal, architecture §11.3–§11.4).
        NativeNotReady => "native_not_ready",
        // Pairing and device authentication (docs/02-gateway/02.07).
        /// The pairing code is past its expiry.
        PairingExpired => "pairing_expired",
        /// The pairing code is unknown, was already used or was withdrawn
        /// (the Mac's sheet closed); `details.reason` says which.
        PairingInvalid => "pairing_invalid",
        /// This device's key was revoked on the hub.
        DeviceRevoked => "device_revoked",
        // Files protocol (crate::files, docs/01-overview/01.04-files.md).
        /// The path does not exist.
        NotFound => "not_found",
        /// The path existed at the revision the client gave and is gone.
        Deleted => "deleted",
        /// The source may not read it (EACCES/EPERM).
        PermissionDenied => "permission_denied",
        /// Larger than the view's limit; `details.size`, `details.limit`.
        TooLarge => "too_large",
        /// Not text or a known image; `details.size`.
        Binary => "binary",
        /// A FIFO, socket or device (never opened), or a directory read as a file.
        NotRegularFile => "not_regular_file",
        /// A file listed as a directory.
        NotDirectory => "not_directory",
        /// The path (or a symlink in it) leaves the root.
        OutsideRoot => "outside_root",
        /// The workspace's directory no longer exists (worktree removed).
        RootGone => "root_gone",
        /// `files.stream` of a file whose first bytes are not audio or video
        /// (`details.kind`: `text`, `image` or `binary`).
        NotMedia => "not_media",
        // Git changes (crate::git, docs/01-overview/01.05-changes.md).
        /// The root is not inside a Git work tree; `details.reason`:
        /// `no_repository`, `bare`, `no_work_tree`, `unsafe_directory`.
        NotARepository => "not_a_repository",
        /// The machine has no usable `git`; `details.reason`: `missing`,
        /// `too_old` (`details.version`, `details.min`).
        GitUnavailable => "git_unavailable",
        /// `git` failed or took too long; `details.reason`: `timeout`,
        /// `exit` (`details.stderr`: its first line).
        GitFailed => "git_failed",
        // Forwarding (crate::forward, docs/01-overview/01.06-forwarding.md).
        /// Nothing accepts connections on the machine's loopback port
        /// (`details.port`).
        ConnectionRefused => "connection_refused",
        /// Connecting to the port failed otherwise; `details.reason`:
        /// `timeout` or the OS error.
        ConnectFailed => "connect_failed",
        // Attachments (crate::attachment, docs/01-overview/01.07-attachments.md).
        /// No such attachment for this device and target (never made, removed,
        /// another device's, or another conversation's).
        AttachmentUnknown => "attachment_unknown",
        /// The attachment expired (unused too long), or a referenced file is
        /// gone or changed (`details.reason`: `expired`, `file_gone`, `file_changed`).
        AttachmentExpired => "attachment_expired",
        /// The upload is not finished (`details.received`, `details.size`).
        AttachmentIncomplete => "attachment_incomplete",
        /// More attachments than a message takes (`details.max_count`).
        TooMany => "too_many",
        /// The received bytes do not have the declared SHA-256 (the upload is dropped).
        DigestMismatch => "digest_mismatch",
        /// The machine's attachment store is full (`details.limit`).
        StoreFull => "store_full",
        /// This agent (or this file type for it) cannot take attachments.
        NotSupported => "not_supported",
        // Workspace Groups (crate::groups, protocol/workspace-groups.md).
        /// No such group in the store (deleted elsewhere).
        GroupNotFound => "group_not_found",
        /// `groups.create` with an existing group id and another name.
        GroupExists => "group_exists",
        /// A group name that is empty after trimming, longer than 64
        /// scalar values, or holds a control character.
        InvalidName => "invalid_name",
        // Account usage (crate::account_usage, protocol/account-usage.md).
        /// `account_usage.configure` with a document that fails
        /// `UsageSettings::validate`.
        InvalidSettings => "invalid_settings",
    }
}

open_enum! {
    /// Whether and how a failed request may be retried.
    pub enum Retry {
        /// Retry reads, or the same command ID only.
        Safe => "safe",
        AfterResync => "after_resync",
        UserAction => "user_action",
        Never => "never",
    }
}

/// Structured business error, carried in JSON-RPC `error.data`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct ApiError {
    pub code: ApiErrorCode,
    pub message: String,
    pub retry: Retry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Map<String, serde_json::Value>>,
}

impl ApiError {
    pub fn new(code: impl Into<ApiErrorCode>, message: impl Into<String>, retry: Retry) -> Self {
        ApiError {
            code: code.into(),
            message: message.into(),
            retry,
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Map<String, serde_json::Value>) -> Self {
        self.details = Some(details);
        self
    }
}
