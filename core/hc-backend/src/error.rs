//! Errors as Yahui's `ApiError` (architecture §11.1, 02.06 "错误").

use hc_client::Error as HcError;
use serde_json::{Map, Value, json};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

use crate::edit::EditError;

pub fn offline() -> ApiError {
    ApiError::new(ApiErrorCode::RuntimeOffline, "not connected to herdr-core", Retry::Safe)
}

pub fn conflict(message: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::LayoutConflict, message, Retry::AfterResync)
}

pub fn not_supported(message: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::CommandNotSupported, message, Retry::Never)
}

/// A request that cannot be carried out as given (implementation-only code:
/// the protocol does not enumerate it, a client decodes it as unknown).
pub fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new("invalid_input", message, Retry::Never)
}

pub fn outcome_unknown(method: &str) -> ApiError {
    ApiError::new(ApiErrorCode::OutcomeUnknown, format!("{method}: no reply from herdr-core in time"), Retry::Never)
}

pub fn edit(e: EditError) -> ApiError {
    match e {
        EditError::NotFound(m) => conflict(m),
        EditError::Invalid(m) => invalid(m),
    }
}

pub fn git(message: impl Into<String>) -> ApiError {
    ApiError::new("git_failed", message, Retry::UserAction)
}

/// `name_taken` of `worktree.create`; `which` is `"branch"` or `"path"`
/// (`details.conflict`).
pub fn name_taken(which: &str, message: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::NameTaken, message, Retry::UserAction).with_details(details(json!({"conflict": which})))
}

fn details(pairs: Value) -> Map<String, Value> {
    pairs.as_object().cloned().unwrap_or_default()
}

/// A core error: its stable `kind` becomes the code where Yahui has the same
/// meaning (`name_taken`), else the code is the kind itself (open vocabulary)
/// with `details.backend_kind`.
pub fn from_core(method: &str, e: HcError) -> ApiError {
    match e {
        HcError::Rpc(r) => {
            let code: ApiErrorCode = match r.kind.as_str() {
                "name_taken" => ApiErrorCode::NameTaken,
                "unavailable" => ApiErrorCode::Unknown("unavailable".into()),
                other => ApiErrorCode::from(other),
            };
            let retry = match r.kind.as_str() {
                "unavailable" | "spawn_pending" => Retry::AfterResync,
                _ => Retry::Never,
            };
            ApiError::new(code, format!("{method}: {}", r.message), retry)
                .with_details(details(json!({"backend_kind": r.kind, "hint": r.hint})))
        }
        HcError::Closed | HcError::Io(_) => {
            ApiError::new(ApiErrorCode::OutcomeUnknown, format!("{method}: lost the core before it answered"), Retry::Never)
        }
        HcError::Decode(d) => ApiError::new("backend_error", format!("{method}: unexpected reply: {d}"), Retry::Never),
    }
}

/// The core's error kind, if `e` came from the core.
pub fn backend_kind(e: &ApiError) -> Option<&str> {
    e.details.as_ref()?.get("backend_kind")?.as_str()
}
