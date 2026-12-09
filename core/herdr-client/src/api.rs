//! Herdr's JSON API (`herdr.sock`): one newline-delimited JSON request per
//! connection, one response line (upstream `src/api/server.rs`
//! `handle_connection_with_stop`). Requests and responses use Herdr's own
//! types from `herdr_wire::api::schema`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use herdr_wire::api::schema::{
    EmptyParams, ErrorResponse, LayoutDescription, LayoutExportParams, LayoutSetSplitRatioParams,
    Method, PaneInfo, PaneMoveDestination, PaneMoveParams, PaneMoveResult, PaneProcessInfo,
    PaneProcessInfoParams, PaneReadResult, PaneRenameParams, PaneSendInputParams, PaneSplitParams,
    PaneSwapParams, PaneSwapResult, PaneTarget, PaneZoomParams, PaneZoomResult, ReadFormat,
    ReadSource, Request, ResponseResult, SessionSnapshot, SuccessResponse, TabCreateParams,
    TabInfo, TabMoveParams, TabRenameParams, TabTarget, WorkspaceCloseParams,
    WorkspaceCreateParams, WorkspaceInfo, WorkspaceMoveParams, WorkspaceRenameParams,
    WorkspaceTarget, WorktreeCreateParams, WorktreeInfo, WorktreeListParams, WorktreeOpenParams,
    WorktreeRemoveParams, WorktreeSourceInfo,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Default time allowed for one request (connect, write, response line).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Error from a JSON API call.
#[derive(Debug)]
pub enum ApiError {
    /// Connecting, writing or reading the socket failed.
    Io(std::io::Error),
    /// The request did not complete in time.
    Timeout,
    /// The server closed the connection without a response line.
    NoResponse,
    /// The response line is not a Herdr success or error response, or the
    /// result is not the type the typed helper expects.
    Protocol(String),
    /// Herdr answered with an error response; `code` is Herdr's code (e.g.
    /// `not_found`, `invalid_request`, `events_lost`).
    Herdr { code: String, message: String },
}

impl ApiError {
    /// Herdr's error code, when this is a Herdr error response.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Herdr { code, .. } => Some(code),
            _ => None,
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "herdr api i/o: {e}"),
            Self::Timeout => f.write_str("herdr api request timed out"),
            Self::NoResponse => f.write_str("herdr api closed the connection without a response"),
            Self::Protocol(m) => write!(f, "herdr api protocol: {m}"),
            Self::Herdr { code, message } => write!(f, "herdr api error {code}: {message}"),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Client for one Herdr server's JSON API socket. Cheap to clone; every call
/// opens its own connection.
#[derive(Debug, Clone)]
pub struct ApiClient {
    socket: PathBuf,
    timeout: Duration,
    ids: Arc<AtomicU64>,
    id_prefix: Arc<str>,
    observer: Option<Observer>,
}

/// Watches the calls a client makes (a caller's latency traces, say).
pub trait CallObserver: Send + Sync {
    /// Whether to report the call about to be made (asked before each
    /// call; keep it cheap).
    fn wants(&self) -> bool;
    /// One call: Herdr's method, how long it took, and how it failed
    /// (Herdr's error code, or `timeout`, `no_response`, `io`, `protocol`).
    fn observed(&self, method: &str, elapsed: Duration, error: Option<&str>);
}

#[derive(Clone)]
struct Observer(Arc<dyn CallObserver>);

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Observer")
    }
}

impl ApiError {
    /// A word for how the call failed (for observers).
    fn kind(&self) -> &str {
        match self {
            Self::Io(_) => "io",
            Self::Timeout => "timeout",
            Self::NoResponse => "no_response",
            Self::Protocol(_) => "protocol",
            Self::Herdr { code, .. } => code,
        }
    }
}

/// Splits one response line into Herdr's success result or error.
pub(crate) fn parse_response_value(line: &str) -> Result<Value, ApiError> {
    let value: Value = serde_json::from_str(line)
        .map_err(|e| ApiError::Protocol(format!("invalid response json: {e}")))?;
    if value.get("error").is_some() {
        let error: ErrorResponse = serde_json::from_value(value)
            .map_err(|e| ApiError::Protocol(format!("invalid error response: {e}")))?;
        return Err(ApiError::Herdr {
            code: error.error.code,
            message: error.error.message,
        });
    }
    match value {
        Value::Object(mut map) => map
            .remove("result")
            .ok_or_else(|| ApiError::Protocol("response has neither result nor error".into())),
        _ => Err(ApiError::Protocol("response is not an object".into())),
    }
}

pub(crate) fn typed_result(result: Value) -> Result<ResponseResult, ApiError> {
    // Same shape as `SuccessResponse::result`.
    serde_json::from_value::<SuccessResponse>(serde_json::json!({"id": "", "result": result}))
        .map(|r| r.result)
        .map_err(|e| ApiError::Protocol(format!("unexpected result shape: {e}")))
}

fn unexpected(what: &str, got: &ResponseResult) -> ApiError {
    ApiError::Protocol(format!("expected {what} result, got {got:?}"))
}

impl ApiClient {
    /// A client for the JSON API socket at `socket`.
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            timeout: DEFAULT_REQUEST_TIMEOUT,
            ids: Arc::new(AtomicU64::new(1)),
            id_prefix: Arc::from(format!("herdr-client-{}", std::process::id())),
            observer: None,
        }
    }

    /// Reports every call to `observer` (when it wants it).
    pub fn with_observer(mut self, observer: Arc<dyn CallObserver>) -> Self {
        self.observer = Some(Observer(observer));
        self
    }

    /// The observer, when it wants the call about to be made.
    fn watching(&self) -> Option<(&Arc<dyn CallObserver>, Instant)> {
        self.observer
            .as_ref()
            .filter(|o| o.0.wants())
            .map(|o| (&o.0, Instant::now()))
    }

    /// Sets the per-request timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The JSON API socket path.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub(crate) fn next_id(&self) -> String {
        format!(
            "{}-{}",
            self.id_prefix,
            self.ids.fetch_add(1, Ordering::Relaxed)
        )
    }

    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    async fn round_trip(&self, line: String) -> Result<String, ApiError> {
        let work = async {
            let stream = UnixStream::connect(&self.socket).await?;
            let (read, mut write) = stream.into_split();
            write.write_all(line.as_bytes()).await?;
            write.write_all(b"\n").await?;
            write.flush().await?;
            let mut reader = BufReader::new(read);
            let mut response = String::new();
            let n = reader.read_line(&mut response).await?;
            if n == 0 {
                return Err(ApiError::NoResponse);
            }
            Ok(response)
        };
        tokio::time::timeout(self.timeout, work)
            .await
            .map_err(|_| ApiError::Timeout)?
    }

    /// Raw escape hatch: calls `method` with `params` and returns the
    /// `result` object as JSON.
    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value, ApiError> {
        let line = serde_json::json!({"id": self.next_id(), "method": method, "params": params})
            .to_string();
        let watching = self.watching();
        let r = match self.round_trip(line).await {
            Ok(response) => parse_response_value(&response),
            Err(e) => Err(e),
        };
        if let Some((o, start)) = watching {
            o.observed(
                method,
                start.elapsed(),
                r.as_ref().err().map(ApiError::kind),
            );
        }
        r
    }

    /// Calls a typed Herdr method and returns the typed result.
    pub async fn call(&self, method: Method) -> Result<ResponseResult, ApiError> {
        let request = Request {
            id: self.next_id(),
            method,
        };
        let line = serde_json::to_string(&request)
            .map_err(|e| ApiError::Protocol(format!("encoding request: {e}")))?;
        let watching = self.watching();
        let method = watching.and_then(|_| {
            serde_json::from_str::<Value>(&line)
                .ok()
                .and_then(|v| v.get("method").and_then(Value::as_str).map(str::to_owned))
        });
        let r = match self.round_trip(line).await {
            Ok(response) => parse_response_value(&response).and_then(typed_result),
            Err(e) => Err(e),
        };
        if let (Some((o, start)), Some(m)) = (watching, method) {
            o.observed(&m, start.elapsed(), r.as_ref().err().map(ApiError::kind));
        }
        r
    }

    // ------------------------------------------------------------------
    // Typed helpers.
    // ------------------------------------------------------------------

    /// `ping`: returns (version, protocol).
    pub async fn ping(&self) -> Result<(String, u32), ApiError> {
        let v = self.call_raw("ping", serde_json::json!({})).await?;
        let version = v
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let protocol = v.get("protocol").and_then(Value::as_u64).unwrap_or(0) as u32;
        Ok((version, protocol))
    }

    /// `server.stop`.
    pub async fn server_stop(&self) -> Result<(), ApiError> {
        self.call(Method::ServerStop(EmptyParams {}))
            .await
            .map(|_| ())
    }

    /// `session.snapshot`.
    pub async fn session_snapshot(&self) -> Result<SessionSnapshot, ApiError> {
        match self.call(Method::SessionSnapshot(EmptyParams {})).await? {
            ResponseResult::SessionSnapshot { snapshot } => Ok(*snapshot),
            other => Err(unexpected("session_snapshot", &other)),
        }
    }

    /// `layout.export` for a tab (or the tab containing `pane_id`).
    pub async fn layout_export(
        &self,
        tab_id: Option<&str>,
        pane_id: Option<&str>,
    ) -> Result<LayoutDescription, ApiError> {
        let params = LayoutExportParams {
            tab_id: tab_id.map(Into::into),
            pane_id: pane_id.map(Into::into),
        };
        match self.call(Method::LayoutExport(params)).await? {
            ResponseResult::LayoutExport { layout } => Ok(layout),
            other => Err(unexpected("layout_export", &other)),
        }
    }

    /// `pane.process_info`.
    pub async fn pane_process_info(&self, pane_id: &str) -> Result<PaneProcessInfo, ApiError> {
        let params = PaneProcessInfoParams {
            pane_id: Some(pane_id.into()),
        };
        match self.call(Method::PaneProcessInfo(params)).await? {
            ResponseResult::PaneProcessInfo { process_info } => Ok(process_info),
            other => Err(unexpected("pane_process_info", &other)),
        }
    }

    /// `pane.read`. (Herdr's `PaneReadParams` has a crate-private field, so
    /// the request is built as JSON with the same field names.)
    pub async fn pane_read(
        &self,
        pane_id: &str,
        source: ReadSource,
        lines: Option<u32>,
        format: ReadFormat,
        strip_ansi: bool,
    ) -> Result<PaneReadResult, ApiError> {
        let mut params = serde_json::json!({
            "pane_id": pane_id,
            "source": source,
            "format": format,
            "strip_ansi": strip_ansi,
        });
        if let Some(lines) = lines {
            params["lines"] = lines.into();
        }
        match typed_result(self.call_raw("pane.read", params).await?)? {
            ResponseResult::PaneRead { read } => Ok(read),
            other => Err(unexpected("pane_read", &other)),
        }
    }

    /// `pane.send_input` (text and/or Herdr key names). This is the JSON API
    /// input path, not the ClientShell semantic input path.
    pub async fn pane_send_input(
        &self,
        pane_id: &str,
        text: &str,
        keys: &[&str],
    ) -> Result<(), ApiError> {
        let params = PaneSendInputParams {
            pane_id: pane_id.into(),
            text: text.into(),
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
        };
        self.call(Method::PaneSendInput(params)).await.map(|_| ())
    }

    /// `workspace.create`.
    pub async fn workspace_create(
        &self,
        params: WorkspaceCreateParams,
    ) -> Result<(WorkspaceInfo, TabInfo, PaneInfo), ApiError> {
        match self.call(Method::WorkspaceCreate(params)).await? {
            ResponseResult::WorkspaceCreated {
                workspace,
                tab,
                root_pane,
            } => Ok((workspace, tab, root_pane)),
            other => Err(unexpected("workspace_created", &other)),
        }
    }

    /// `workspace.rename`.
    pub async fn workspace_rename(
        &self,
        workspace_id: &str,
        label: &str,
    ) -> Result<WorkspaceInfo, ApiError> {
        let params = WorkspaceRenameParams {
            workspace_id: workspace_id.into(),
            label: label.into(),
        };
        match self.call(Method::WorkspaceRename(params)).await? {
            ResponseResult::WorkspaceInfo { workspace } => Ok(workspace),
            other => Err(unexpected("workspace_info", &other)),
        }
    }

    /// `workspace.move`. Returns the raw result (Herdr answers with the
    /// moved workspace).
    pub async fn workspace_move(
        &self,
        workspace_id: &str,
        insert_index: usize,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::WorkspaceMove(WorkspaceMoveParams {
            workspace_id: workspace_id.into(),
            insert_index,
        }))
        .await
    }

    /// `workspace.close`.
    pub async fn workspace_close(&self, workspace_id: &str) -> Result<(), ApiError> {
        self.workspace_close_with(workspace_id, false).await
    }

    /// `workspace.close` with `close_group` (Herdr closes a worktree group's
    /// main workspace only together with its linked worktrees).
    pub async fn workspace_close_with(
        &self,
        workspace_id: &str,
        close_group: bool,
    ) -> Result<(), ApiError> {
        self.call(Method::WorkspaceClose(WorkspaceCloseParams {
            workspace_id: workspace_id.into(),
            close_group,
        }))
        .await
        .map(|_| ())
    }

    /// `workspace.move_block`: moves `workspace_ids` (in this order) as one
    /// block before `before_workspace_id` (`None`: to the end).
    pub async fn workspace_move_block(
        &self,
        workspace_ids: Vec<String>,
        before_workspace_id: Option<String>,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::WorkspaceMoveBlock(
            crate::wire::api::schema::WorkspaceMoveBlockParams {
                workspace_ids,
                before_workspace_id,
            },
        ))
        .await
    }

    /// `workspace.focus`. NOTE: through the public API this moves every
    /// ClientShell client to the newly focused tab
    /// (upstream `focus_all_shell_clients_on_default_target`); a ClientShell
    /// connection selects its own view with its endpoint request instead.
    pub async fn workspace_focus(&self, workspace_id: &str) -> Result<(), ApiError> {
        self.call(Method::WorkspaceFocus(WorkspaceTarget {
            workspace_id: workspace_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `tab.create`.
    pub async fn tab_create(
        &self,
        params: TabCreateParams,
    ) -> Result<(TabInfo, PaneInfo), ApiError> {
        match self.call(Method::TabCreate(params)).await? {
            ResponseResult::TabCreated { tab, root_pane } => Ok((tab, root_pane)),
            other => Err(unexpected("tab_created", &other)),
        }
    }

    /// `tab.rename`.
    pub async fn tab_rename(&self, tab_id: &str, label: &str) -> Result<TabInfo, ApiError> {
        match self
            .call(Method::TabRename(TabRenameParams {
                tab_id: tab_id.into(),
                label: label.into(),
            }))
            .await?
        {
            ResponseResult::TabInfo { tab } => Ok(tab),
            other => Err(unexpected("tab_info", &other)),
        }
    }

    /// `tab.move`.
    pub async fn tab_move(
        &self,
        tab_id: &str,
        insert_index: usize,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::TabMove(TabMoveParams {
            tab_id: tab_id.into(),
            insert_index,
        }))
        .await
    }

    /// `tab.close`.
    pub async fn tab_close(&self, tab_id: &str) -> Result<(), ApiError> {
        self.call(Method::TabClose(TabTarget {
            tab_id: tab_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `tab.focus`. Same caveat as [`Self::workspace_focus`].
    pub async fn tab_focus(&self, tab_id: &str) -> Result<(), ApiError> {
        self.call(Method::TabFocus(TabTarget {
            tab_id: tab_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `pane.split`.
    pub async fn pane_split(&self, params: PaneSplitParams) -> Result<PaneInfo, ApiError> {
        match self.call(Method::PaneSplit(params)).await? {
            ResponseResult::PaneInfo { pane } => Ok(pane),
            other => Err(unexpected("pane_info", &other)),
        }
    }

    /// `pane.close`.
    pub async fn pane_close(&self, pane_id: &str) -> Result<(), ApiError> {
        self.call(Method::PaneClose(PaneTarget {
            pane_id: pane_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `pane.rename` (`None` clears the label).
    pub async fn pane_rename(
        &self,
        pane_id: &str,
        label: Option<&str>,
    ) -> Result<PaneInfo, ApiError> {
        match self
            .call(Method::PaneRename(PaneRenameParams {
                pane_id: pane_id.into(),
                label: label.map(Into::into),
            }))
            .await?
        {
            ResponseResult::PaneInfo { pane } => Ok(pane),
            other => Err(unexpected("pane_info", &other)),
        }
    }

    /// `pane.move`.
    pub async fn pane_move(
        &self,
        pane_id: &str,
        destination: PaneMoveDestination,
        focus: bool,
    ) -> Result<PaneMoveResult, ApiError> {
        match self
            .call(Method::PaneMove(PaneMoveParams {
                pane_id: pane_id.into(),
                destination,
                focus,
            }))
            .await?
        {
            ResponseResult::PaneMove { move_result } => Ok(move_result),
            other => Err(unexpected("pane_move", &other)),
        }
    }

    /// `pane.swap`.
    pub async fn pane_swap(&self, params: PaneSwapParams) -> Result<PaneSwapResult, ApiError> {
        match self.call(Method::PaneSwap(params)).await? {
            ResponseResult::PaneSwap { swap } => Ok(swap),
            other => Err(unexpected("pane_swap", &other)),
        }
    }

    /// `pane.zoom`. Herdr focuses `params.pane_id` first, whatever the mode
    /// (upstream `app/actions.rs` `apply_pane_zoom`).
    pub async fn pane_zoom(&self, params: PaneZoomParams) -> Result<PaneZoomResult, ApiError> {
        match self.call(Method::PaneZoom(params)).await? {
            ResponseResult::PaneZoom { zoom } => Ok(zoom),
            other => Err(unexpected("pane_zoom", &other)),
        }
    }

    /// `layout.set_split_ratio`.
    pub async fn layout_set_split_ratio(
        &self,
        params: LayoutSetSplitRatioParams,
    ) -> Result<LayoutDescription, ApiError> {
        match self.call(Method::LayoutSetSplitRatio(params)).await? {
            ResponseResult::LayoutSplitRatioSet { layout } => Ok(layout),
            other => Err(unexpected("layout_split_ratio_set", &other)),
        }
    }

    /// `worktree.list`.
    pub async fn worktree_list(
        &self,
        params: WorktreeListParams,
    ) -> Result<(WorktreeSourceInfo, Vec<WorktreeInfo>), ApiError> {
        match self.call(Method::WorktreeList(params)).await? {
            ResponseResult::WorktreeList { source, worktrees } => Ok((source, worktrees)),
            other => Err(unexpected("worktree_list", &other)),
        }
    }

    /// `worktree.create`.
    pub async fn worktree_create(
        &self,
        params: WorktreeCreateParams,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::WorktreeCreate(params)).await
    }

    /// `worktree.open`.
    pub async fn worktree_open(
        &self,
        params: WorktreeOpenParams,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::WorktreeOpen(params)).await
    }

    /// `worktree.remove`.
    pub async fn worktree_remove(
        &self,
        params: WorktreeRemoveParams,
    ) -> Result<ResponseResult, ApiError> {
        self.call(Method::WorktreeRemove(params)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_response_carries_code() {
        let err = parse_response_value(
            r#"{"id":"1","error":{"code":"not_found","message":"no such pane"}}"#,
        )
        .unwrap_err();
        assert_eq!(err.code(), Some("not_found"));
    }

    #[test]
    fn success_response_is_typed() {
        let v = parse_response_value(
            r#"{"id":"1","result":{"type":"tab_info","tab":{"tab_id":"w1:t1","workspace_id":"w1","number":1,"label":"x","focused":true,"pane_count":1,"agent_status":"idle"}}}"#,
        )
        .unwrap();
        match typed_result(v).unwrap() {
            ResponseResult::TabInfo { tab } => assert_eq!(tab.label, "x"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn typed_request_serializes_like_herdr() {
        let request = Request {
            id: "a".into(),
            method: Method::TabClose(TabTarget {
                tab_id: "w1:t2".into(),
            }),
        };
        let v: Value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"id":"a","method":"tab.close","params":{"tab_id":"w1:t2"}})
        );
    }
}
