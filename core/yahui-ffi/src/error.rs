//! The one error type of the FFI surface.

use yahui_client::{CallError, NotReady, ViewError};

/// Why a call failed. `Refused` and `ViewClosed` carry the protocol's
/// business error code (`forbidden`, `target_stale`, `resource_limit`,
/// `event_overflow`, …; an open vocabulary, compare as strings).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    /// The hub or the source refused the request.
    #[error("{code}: {message}")]
    Refused {
        code: String,
        message: String,
        /// The protocol's retry hint (`safe`, `after_resync`, `user_action`,
        /// `never`), when given.
        retry: Option<String>,
    },
    /// No hub currently reaches the machine (or discovery has not settled).
    #[error("no route to machine {machine_id}")]
    NoRoute { machine_id: String },
    /// An id that is not in the current state (machine, runtime, tab, …).
    #[error("not found: {message}")]
    NotFound { message: String },
    /// Malformed input, or input that does not fit the view's mode.
    #[error("invalid input: {message}")]
    InvalidInput { message: String },
    /// The input was not sent: the view is being reopened, the native
    /// connection is down, the terminal has no frame in the current epoch
    /// yet, the input queue is full, or an earlier input failed (`reason`).
    #[error("not ready: {message}")]
    NotReady {
        reason: NotReadyReason,
        message: String,
    },
    /// The input may or may not have been applied; it is never resent.
    #[error("outcome unknown: {message}")]
    OutcomeUnknown { message: String },
    /// The view ended (`code` as in the view's `closed` event).
    #[error("view closed ({code}): {message}")]
    ViewClosed { code: String, message: String },
    /// The hub connection ended before the answer.
    #[error("disconnected: {message}")]
    Disconnected { message: String },
    #[error("timed out: {message}")]
    Timeout { message: String },
    /// The client was shut down.
    #[error("the client was shut down")]
    Shutdown,
    #[error("{message}")]
    Internal { message: String },
}

/// Why an input was not sent (see `FfiError::NotReady`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum NotReadyReason {
    /// The library is reopening the view (after an overflow, a route move,
    /// a lost connection): the view continues with a repaint.
    Recovering,
    /// The native connection behind the view is down.
    Reconnecting,
    /// No `Full` output of the terminal in the current epoch yet.
    NoFrame,
    /// Too many inputs waiting, or an input waited too long to be sent.
    Backlog,
    /// An earlier input of this view failed; inputs queued behind it were
    /// not sent.
    AfterFailure,
}

impl From<NotReady> for NotReadyReason {
    fn from(r: NotReady) -> Self {
        match r {
            NotReady::Recovering => NotReadyReason::Recovering,
            NotReady::Reconnecting => NotReadyReason::Reconnecting,
            NotReady::NoFrame => NotReadyReason::NoFrame,
            NotReady::Backlog => NotReadyReason::Backlog,
            NotReady::AfterFailure => NotReadyReason::AfterFailure,
        }
    }
}

impl FfiError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        FfiError::InvalidInput {
            message: message.into(),
        }
    }
}

/// Code and message of a failed request (the business code when the error
/// carries one, else `rpc_error` / `disconnected`).
pub(crate) fn call_error_parts(e: &CallError) -> (String, String, Option<String>) {
    match e {
        CallError::Closed => (
            "disconnected".into(),
            "the hub connection ended before the answer".into(),
            None,
        ),
        CallError::Timeout(d) => (
            "timeout".into(),
            format!("no answer from the machine within {} s", d.as_secs()),
            Some("safe".into()),
        ),
        CallError::Rpc(r) => match r.api_error() {
            Some(a) => (
                a.code.as_str().to_owned(),
                a.message,
                Some(a.retry.as_str().to_owned()),
            ),
            None => (
                "rpc_error".into(),
                format!("{}: {}", r.code, r.message),
                None,
            ),
        },
    }
}

impl From<CallError> for FfiError {
    fn from(e: CallError) -> Self {
        match e {
            CallError::Closed => FfiError::Disconnected {
                message: "the hub connection ended before the answer".into(),
            },
            e => {
                let (code, message, retry) = call_error_parts(&e);
                FfiError::Refused {
                    code,
                    message,
                    retry,
                }
            }
        }
    }
}

impl From<ViewError> for FfiError {
    fn from(e: ViewError) -> Self {
        match e {
            ViewError::NoRoute(m) => FfiError::NoRoute {
                machine_id: m.to_string(),
            },
            ViewError::Other(message) => FfiError::NotFound { message },
            ViewError::Refused(c) => c.into(),
            ViewError::Invalid(message) => FfiError::InvalidInput { message },
            ViewError::NotReady { reason, message } => FfiError::NotReady {
                reason: reason.into(),
                message,
            },
            ViewError::OutcomeUnknown(message) => FfiError::OutcomeUnknown { message },
            ViewError::Closed { code, message } => FfiError::ViewClosed { code, message },
            ViewError::Timeout(message) => FfiError::Timeout { message },
            ViewError::Unsupported(message) => FfiError::Refused {
                code: "capability_unavailable".into(),
                message,
                retry: Some("never".into()),
            },
        }
    }
}
