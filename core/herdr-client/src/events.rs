//! `events.subscribe` on a long-lived JSON API connection (upstream
//! `src/api/server.rs` `stream_subscriptions`, `src/api/subscriptions.rs`).
//!
//! The server answers with one `subscription_started` line, then one JSON
//! line per event. A subscription that falls behind the server's retained
//! history gets an error line with code `events_lost` and the stream ends; the
//! caller must take a new `session.snapshot` and subscribe again. Herdr keeps
//! no cross-connection event log.

use herdr_wire::api::schema::{
    EventEnvelope, Request, ResponseResult, Subscription, SubscriptionEventEnvelope,
};
use herdr_wire::api::schema::{EventsSubscribeParams, Method};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::OwnedReadHalf;
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;

use crate::api::{parse_response_value, typed_result, ApiClient, ApiError};

/// One item of an event subscription.
#[derive(Debug, Clone, PartialEq)]
pub enum EventItem {
    /// A lifecycle/layout event (`EventEnvelope`).
    Event(Box<EventEnvelope>),
    /// A per-pane subscription event (agent status, output match, scroll).
    Subscription(SubscriptionEventEnvelope),
    /// A line this version cannot type; kept raw.
    Unknown(Value),
    /// Terminal item: the stream is over. Nothing follows it.
    End(StreamEnd),
}

/// Why an event stream ended. In every case the caller must resnapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEnd {
    /// Herdr reported `events_lost`: the subscription fell behind retained
    /// history.
    EventsLost { message: String },
    /// Herdr ended the stream with another error response.
    Error { code: String, message: String },
    /// The server closed the connection (e.g. it stopped).
    Disconnected,
    /// Reading failed or a line was not JSON.
    Io(String),
}

/// A live subscription. Dropping it closes the connection.
pub struct EventStream {
    lines: Lines<BufReader<OwnedReadHalf>>,
    // Kept open: the server stops the subscription when the client hangs up.
    _write: OwnedWriteHalf,
    ended: bool,
}

impl EventStream {
    /// Next item. After [`EventItem::End`] it returns `None`.
    pub async fn next(&mut self) -> Option<EventItem> {
        if self.ended {
            return None;
        }
        let item = match self.lines.next_line().await {
            Ok(Some(line)) if line.trim().is_empty() => return Box::pin(self.next()).await,
            Ok(Some(line)) => classify_line(&line),
            Ok(None) => EventItem::End(StreamEnd::Disconnected),
            Err(e) => EventItem::End(StreamEnd::Io(e.to_string())),
        };
        if matches!(item, EventItem::End(_)) {
            self.ended = true;
        }
        Some(item)
    }
}

/// Classifies one subscription stream line.
pub fn classify_line(line: &str) -> EventItem {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return EventItem::End(StreamEnd::Io(format!("invalid event json: {e}"))),
    };
    if let Some(error) = value.get("error") {
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        return EventItem::End(if code == "events_lost" {
            StreamEnd::EventsLost { message }
        } else {
            StreamEnd::Error { code, message }
        });
    }
    if let Ok(event) = serde_json::from_value::<EventEnvelope>(value.clone()) {
        return EventItem::Event(Box::new(event));
    }
    if let Ok(event) = serde_json::from_value::<SubscriptionEventEnvelope>(value.clone()) {
        return EventItem::Subscription(event);
    }
    EventItem::Unknown(value)
}

/// The lifecycle and layout event types that describe a session's directory
/// (workspaces, worktrees, tabs, panes, layout). Agent status is carried by
/// `workspace.updated` / `pane.updated` / `pane.agent_detected`; Herdr's
/// `pane.agent_status_changed` subscription is per pane, see
/// [`agent_status_subscription`].
pub fn directory_subscriptions() -> Vec<Subscription> {
    vec![
        Subscription::WorkspaceCreated {},
        Subscription::WorkspaceUpdated {},
        Subscription::WorkspaceMetadataUpdated {},
        Subscription::WorkspaceRenamed {},
        Subscription::WorkspaceMoved {},
        Subscription::WorkspaceReordered {},
        Subscription::WorkspaceClosed {},
        Subscription::WorkspaceFocused {},
        Subscription::WorktreeCreated {},
        Subscription::WorktreeOpened {},
        Subscription::WorktreeRemoved {},
        Subscription::TabCreated {},
        Subscription::TabClosed {},
        Subscription::TabFocused {},
        Subscription::TabRenamed {},
        Subscription::TabMoved {},
        Subscription::PaneCreated {},
        Subscription::PaneClosed {},
        Subscription::PaneUpdated {},
        Subscription::PaneFocused {},
        Subscription::PaneMoved {},
        Subscription::PaneExited {},
        Subscription::PaneAgentDetected {},
        Subscription::LayoutUpdated {},
    ]
}

/// `pane.agent_status_changed` for one pane (any status).
pub fn agent_status_subscription(pane_id: &str) -> Subscription {
    Subscription::PaneAgentStatusChanged {
        pane_id: pane_id.into(),
        agent_status: None,
    }
}

impl ApiClient {
    /// Opens `events.subscribe` with `subscriptions` and waits for
    /// `subscription_started`. A setup error (e.g. unknown pane) is returned
    /// as [`ApiError::Herdr`].
    pub async fn subscribe(
        &self,
        subscriptions: Vec<Subscription>,
    ) -> Result<EventStream, ApiError> {
        let request = Request {
            id: self.next_id(),
            method: Method::EventsSubscribe(EventsSubscribeParams { subscriptions }),
        };
        let mut line = serde_json::to_string(&request)
            .map_err(|e| ApiError::Protocol(format!("encoding request: {e}")))?;
        line.push('\n');
        let setup = async {
            let stream = UnixStream::connect(self.socket()).await?;
            let (read, mut write) = stream.into_split();
            write.write_all(line.as_bytes()).await?;
            write.flush().await?;
            let mut lines = BufReader::new(read).lines();
            let first = lines.next_line().await?.ok_or(ApiError::NoResponse)?;
            match typed_result(parse_response_value(&first)?)? {
                ResponseResult::SubscriptionStarted {} => Ok(EventStream {
                    lines,
                    _write: write,
                    ended: false,
                }),
                other => Err(ApiError::Protocol(format!(
                    "expected subscription_started, got {other:?}"
                ))),
            }
        };
        tokio::time::timeout(self.timeout(), setup)
            .await
            .map_err(|_| ApiError::Timeout)?
    }

    /// [`Self::subscribe`] to [`directory_subscriptions`] plus
    /// `pane.agent_status_changed` for each pane in `agent_status_panes`.
    pub async fn subscribe_directory(
        &self,
        agent_status_panes: &[String],
    ) -> Result<EventStream, ApiError> {
        let mut subs = directory_subscriptions();
        subs.extend(
            agent_status_panes
                .iter()
                .map(|p| agent_status_subscription(p)),
        );
        self.subscribe(subs).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdr_wire::api::schema::{EventData, EventKind};

    #[test]
    fn classifies_events_and_terminal_errors() {
        let ev = classify_line(
            r#"{"event":"tab_renamed","data":{"type":"tab_renamed","tab_id":"w1:t1","workspace_id":"w1","label":"x"}}"#,
        );
        match ev {
            EventItem::Event(e) => match *e {
                EventEnvelope {
                    event: EventKind::TabRenamed,
                    data: EventData::TabRenamed { label, .. },
                } => assert_eq!(label, "x"),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        assert_eq!(
            classify_line(r#"{"id":"s","error":{"code":"events_lost","message":"behind"}}"#),
            EventItem::End(StreamEnd::EventsLost {
                message: "behind".into()
            })
        );
        assert!(matches!(
            classify_line(r#"{"id":"s","error":{"code":"server_unavailable","message":"m"}}"#),
            EventItem::End(StreamEnd::Error { .. })
        ));
        assert!(matches!(
            classify_line(r#"{"event":"future.thing","data":{}}"#),
            EventItem::Unknown(_)
        ));
    }

    #[test]
    fn directory_subscriptions_serialize_as_herdr_types() {
        let v = serde_json::to_value(directory_subscriptions()).unwrap();
        assert!(v
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["type"] == "layout.updated"));
        let s = serde_json::to_value(agent_status_subscription("w1:p1")).unwrap();
        assert_eq!(
            s,
            serde_json::json!({"type":"pane.agent_status_changed","pane_id":"w1:p1"})
        );
    }
}
