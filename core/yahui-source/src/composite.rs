//! One source, several backends: a [`Backend`] that serves the runtimes of
//! several child backends (e.g. Herdr and herdr-core on the same machine;
//! docs/02-gateway/02.05 "一台机器上两种后端同时运行时，是同一个 machine 下的两个
//! runtime").
//!
//! # Routing
//!
//! Session names repeat across backends (both Herdr and herdr-core call
//! their default session `default`), so the composite names each runtime by
//! a *session key* `<backend kind>/<session name>` ([`Backend::session_key`]).
//! The engine uses that key for every call and every change hint; the
//! composite strips the prefix and hands the child its own session name. The
//! runtime's public identity is unchanged: the engine still derives the
//! runtime id from `(backend kind, session name)` as reported in
//! [`RuntimeInfo`], so a runtime has the same id whether its backend runs
//! alone or next to another one.
//!
//! Each child gets its own [`EventSink::scoped`] view of the engine's sink,
//! which prefixes the child's hints with its kind.
//!
//! # Isolation
//!
//! One child being down must not affect the other's runtimes:
//!
//! - [`Backend::runtimes`] asks all children concurrently, each bounded by
//!   [`CompositeBackend::CHILD_TIMEOUT`] (10 s). A child that fails or times out
//!   contributes its last listed runtimes marked [`Liveness::Stale`] (so its
//!   entities stay in the catalog as stale, as they would with that backend
//!   alone) and the call still succeeds for the others. Only when every child
//!   fails and none ever listed anything is the call an error.
//! - Everything else is routed to exactly one child.
//!
//! A child that reports a runtime of a kind other than the one it was
//! registered with is a wiring error; such runtimes are dropped (logged), so
//! two children can never produce the same runtime id.

use crate::backend::{
    Backend, BackendError, BoxFuture, EventSink, Liveness, NativeSnapshot, RuntimeInfo,
};
use crate::view::{ViewHandle, ViewRequest, ViewSender};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tracing::warn;
use yahui_protocol::catalog::Backend as BackendKind;
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

struct Child {
    kind: BackendKind,
    /// `<kind>/`: the session-key prefix of this child's runtimes.
    prefix: String,
    backend: Arc<dyn Backend>,
    /// The runtimes this child listed last time it answered.
    last: Mutex<Vec<RuntimeInfo>>,
}

/// Several backends behind one [`Backend`]. See the module docs.
pub struct CompositeBackend {
    children: Vec<Child>,
    child_timeout: Duration,
}

impl std::fmt::Debug for CompositeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompositeBackend")
            .field(
                "children",
                &self
                    .children
                    .iter()
                    .map(|c| c.kind.as_str())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// The session key of a runtime of `kind` named `session`.
pub fn session_key(kind: &str, session: &str) -> String {
    format!("{kind}/{session}")
}

impl CompositeBackend {
    /// How long one child may take to list its runtimes before it counts as
    /// failed for that listing.
    pub const CHILD_TIMEOUT: Duration = Duration::from_secs(10);

    /// A composite of `(kind, backend)` children. Kinds must be distinct and
    /// must not contain `/`.
    pub fn new(children: Vec<(BackendKind, Arc<dyn Backend>)>) -> Result<Self, String> {
        if children.is_empty() {
            return Err("a composite backend needs at least one backend".into());
        }
        let mut out: Vec<Child> = Vec::new();
        for (kind, backend) in children {
            if kind.as_str().is_empty() || kind.as_str().contains('/') {
                return Err(format!("invalid backend kind {:?}", kind.as_str()));
            }
            if out.iter().any(|c| c.kind == kind) {
                return Err(format!("backend {} given twice", kind.as_str()));
            }
            out.push(Child {
                prefix: format!("{}/", kind.as_str()),
                kind,
                backend,
                last: Mutex::new(Vec::new()),
            });
        }
        Ok(CompositeBackend {
            children: out,
            child_timeout: Self::CHILD_TIMEOUT,
        })
    }

    /// Another bound for one child's listing (default [`Self::CHILD_TIMEOUT`]).
    pub fn with_child_timeout(mut self, t: Duration) -> Self {
        self.child_timeout = t;
        self
    }

    /// The kinds served, in order.
    pub fn kinds(&self) -> Vec<BackendKind> {
        self.children.iter().map(|c| c.kind.clone()).collect()
    }

    /// The child owning `key` and the child's own session name.
    fn route<'k>(&self, key: &'k str) -> Option<(&Child, &'k str)> {
        self.children
            .iter()
            .find_map(|c| key.strip_prefix(c.prefix.as_str()).map(|s| (c, s)))
    }

    fn unknown(key: &str) -> ApiError {
        ApiError::new(
            ApiErrorCode::TargetStale,
            format!("no runtime {key} on this source"),
            Retry::AfterResync,
        )
    }

    /// What one child contributes to a listing: its answer, else its last
    /// runtimes marked stale. `Err` only when it failed and never answered.
    fn listing(
        &self,
        c: &Child,
        r: Option<Result<Vec<RuntimeInfo>, BackendError>>,
    ) -> Result<Vec<RuntimeInfo>, BackendError> {
        let failed = |why: String| {
            let last = c.last.lock().unwrap();
            warn!(backend = c.kind.as_str(), error = %why,
                "backend did not list its runtimes; keeping its last ones as stale");
            if last.is_empty() {
                return Err(BackendError(format!("{}: {why}", c.kind.as_str())));
            }
            Ok(last
                .iter()
                .cloned()
                .map(|mut i| {
                    i.liveness = Liveness::Stale;
                    i
                })
                .collect())
        };
        match r {
            None => failed(format!(
                "no answer within {} ms",
                self.child_timeout.as_millis()
            )),
            Some(Err(e)) => failed(e.to_string()),
            Some(Ok(infos)) => {
                let (mine, foreign): (Vec<_>, Vec<_>) =
                    infos.into_iter().partition(|i| i.backend == c.kind);
                for i in foreign {
                    warn!(backend = c.kind.as_str(), reported = i.backend.as_str(), session = %i.session_name,
                        "dropping a runtime of another kind reported by this backend");
                }
                *c.last.lock().unwrap() = mine.clone();
                Ok(mine)
            }
        }
    }
}

/// Polls all futures concurrently; results in input order.
async fn join_all<T>(mut futs: Vec<Pin<Box<dyn Future<Output = T> + Send + '_>>>) -> Vec<T> {
    let mut out: Vec<Option<T>> = futs.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (i, f) in futs.iter_mut().enumerate() {
            if out[i].is_some() {
                continue;
            }
            match f.as_mut().poll(cx) {
                Poll::Ready(v) => out[i] = Some(v),
                Poll::Pending => pending = true,
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    out.into_iter().map(|v| v.expect("all ready")).collect()
}

impl Backend for CompositeBackend {
    fn start(&self, sink: EventSink) {
        for c in &self.children {
            c.backend.start(sink.scoped(&c.prefix));
        }
    }

    fn session_key(&self, info: &RuntimeInfo) -> String {
        session_key(info.backend.as_str(), &info.session_name)
    }

    fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>> {
        Box::pin(async move {
            let futs = self
                .children
                .iter()
                .map(|c| {
                    Box::pin(async move {
                        tokio::time::timeout(self.child_timeout, c.backend.runtimes())
                            .await
                            .ok()
                    }) as Pin<Box<dyn Future<Output = _> + Send + '_>>
                })
                .collect();
            let answers = join_all(futs).await;
            let mut out = Vec::new();
            let mut errors = Vec::new();
            for (c, r) in self.children.iter().zip(answers) {
                match self.listing(c, r) {
                    Ok(v) => out.extend(v),
                    Err(e) => errors.push(e.0),
                }
            }
            if errors.len() == self.children.len() {
                return Err(BackendError(errors.join("; ")));
            }
            Ok(out)
        })
    }

    fn snapshot<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.snapshot(s).await,
                None => Err(BackendError(format!("no runtime {session} on this source"))),
            }
        })
    }

    fn execute<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        command: ManagementCommand,
    ) -> BoxFuture<'a, Result<ManagementResult, ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.execute(s, epoch, command).await,
                None => Err(Self::unknown(session)),
            }
        })
    }

    fn worktree_list<'a>(
        &'a self,
        session: &'a str,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.worktree_list(s, workspace).await,
                None => Err(Self::unknown(session)),
            }
        })
    }

    fn open_view<'a>(
        &'a self,
        mut req: ViewRequest,
        events: ViewSender,
    ) -> BoxFuture<'a, Result<ViewHandle, ApiError>> {
        Box::pin(async move {
            let Some((c, s)) = self.route(&req.session) else {
                return Err(Self::unknown(&req.session));
            };
            req.session = s.to_owned();
            c.backend.open_view(req, events).await
        })
    }

    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        Box::pin(async move {
            let (c, s) = self.route(session)?;
            c.backend.terminal_process(s, terminal).await
        })
    }

    fn terminal_screen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<crate::backend::ScreenText, ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.terminal_screen(s, terminal).await,
                None => Err(ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {session}"),
                    Retry::AfterResync,
                )),
            }
        })
    }

    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: crate::backend::AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.agent_input(s, terminal, input).await,
                None => Err(ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {session}"),
                    Retry::AfterResync,
                )),
            }
        })
    }

    fn launch_agent<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        terminal: &'a str,
        line: &'a crate::backend::LaunchLine,
        deadline: std::time::Instant,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.launch_agent(s, epoch, terminal, line, deadline).await,
                None => Err(Self::unknown(session)),
            }
        })
    }

    fn terminal_seen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<bool, ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.terminal_seen(s, terminal).await,
                None => Err(ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {session}"),
                    Retry::AfterResync,
                )),
            }
        })
    }

    fn launch_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: crate::backend::AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.route(session) {
                Some((c, s)) => c.backend.launch_input(s, terminal, input).await,
                None => Err(ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {session}"),
                    Retry::AfterResync,
                )),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeBackend;
    use crate::view::{view_channel, ViewLimits, ViewTarget};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    fn kind(s: &str) -> BackendKind {
        BackendKind::from(s)
    }

    fn fake(k: &str) -> Arc<FakeBackend> {
        Arc::new(FakeBackend::open(None).unwrap().with_kind(k))
    }

    fn cmd(k: &str, v: serde_json::Value) -> ManagementCommand {
        ManagementCommand::parse(k, &v).unwrap().unwrap()
    }

    /// A backend that can be switched to fail its listings (or hang).
    struct Flaky {
        inner: Arc<FakeBackend>,
        fail: AtomicBool,
        hang: AtomicBool,
    }

    impl Backend for Flaky {
        fn start(&self, sink: EventSink) {
            self.inner.start(sink)
        }
        fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>> {
            Box::pin(async move {
                if self.hang.load(Ordering::SeqCst) {
                    std::future::pending::<()>().await;
                }
                if self.fail.load(Ordering::SeqCst) {
                    return Err(BackendError("down".into()));
                }
                self.inner.runtimes().await
            })
        }
        fn snapshot<'a>(
            &'a self,
            s: &'a str,
        ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>> {
            self.inner.snapshot(s)
        }
        fn execute<'a>(
            &'a self,
            s: &'a str,
            e: &'a str,
            c: ManagementCommand,
        ) -> BoxFuture<'a, Result<ManagementResult, ApiError>> {
            self.inner.execute(s, e, c)
        }
        fn worktree_list<'a>(
            &'a self,
            s: &'a str,
            w: &'a str,
        ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>> {
            self.inner.worktree_list(s, w)
        }
    }

    #[test]
    fn construction_rules() {
        assert!(CompositeBackend::new(vec![]).is_err());
        let a: Arc<dyn Backend> = fake("herdr");
        let b: Arc<dyn Backend> = fake("herdr");
        let e = CompositeBackend::new(vec![(kind("herdr"), a.clone()), (kind("herdr"), b)])
            .unwrap_err();
        assert!(e.contains("twice"), "{e}");
        assert!(CompositeBackend::new(vec![(kind("a/b"), a.clone())]).is_err());
        let c = CompositeBackend::new(vec![(kind("herdr"), a)]).unwrap();
        assert_eq!(c.kinds(), vec![kind("herdr")]);
    }

    #[tokio::test]
    async fn lists_both_and_keys_by_kind() {
        let h = fake("herdr");
        let k = fake("herdr-core");
        let c = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), k.clone() as Arc<dyn Backend>),
        ])
        .unwrap();
        let rts = c.runtimes().await.unwrap();
        // The fake world has sessions `lite` and `main`; both children list both.
        let keys: Vec<String> = rts.iter().map(|i| c.session_key(i)).collect();
        assert_eq!(
            keys,
            [
                "herdr/lite",
                "herdr/main",
                "herdr-core/lite",
                "herdr-core/main"
            ]
        );
        // Session names are the children's own, unprefixed (they feed the ids).
        assert!(rts
            .iter()
            .all(|i| i.session_name == "lite" || i.session_name == "main"));
        // Snapshots route by key.
        let s = c.snapshot("herdr-core/main").await.unwrap();
        assert_eq!(s, k.snapshot("main").await.unwrap());
        assert!(c.snapshot("main").await.is_err());
        assert!(c.snapshot("other/main").await.is_err());
    }

    #[tokio::test]
    async fn commands_and_worktrees_reach_only_the_owner() {
        let h = fake("herdr");
        let k = fake("herdr-core");
        let c = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), k.clone() as Arc<dyn Backend>),
        ])
        .unwrap();
        let rts = c.runtimes().await.unwrap();
        let epoch = rts
            .iter()
            .find(|i| i.backend == kind("herdr-core") && i.session_name == "main")
            .unwrap()
            .epoch
            .clone();
        let before_h = h.world();
        c.execute(
            "herdr-core/main",
            &epoch,
            cmd(
                "workspace.rename",
                json!({"workspace_id": "ws-1", "label": "core-only"}),
            ),
        )
        .await
        .unwrap();
        assert_eq!(h.world(), before_h, "the other backend was not touched");
        let snap = k.snapshot("main").await.unwrap();
        assert!(snap.workspaces.iter().any(|w| w.label == "core-only"));
        let e = c
            .execute(
                "nope/main",
                &epoch,
                cmd(
                    "workspace.rename",
                    json!({"workspace_id": "ws-1", "label": "x"}),
                ),
            )
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
        assert_eq!(
            c.worktree_list("herdr/main", "ws-1").await.unwrap(),
            h.worktree_list("main", "ws-1").await.unwrap()
        );
        assert_eq!(
            c.worktree_list("x/main", "ws-1").await.unwrap_err().code,
            ApiErrorCode::TargetStale
        );
    }

    #[tokio::test]
    async fn hints_are_scoped_by_kind() {
        let h = fake("herdr");
        let k = fake("herdr-core");
        let c = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), k.clone() as Arc<dyn Backend>),
        ])
        .unwrap();
        let sink = EventSink::new();
        c.start(sink.clone());
        sink.take();
        k.external(
            "lite",
            &cmd(
                "workspace.rename",
                json!({"workspace_id": "ws-1", "label": "x"}),
            ),
        )
        .unwrap();
        let p = sink.take();
        assert_eq!(
            p.sessions.keys().cloned().collect::<Vec<_>>(),
            ["herdr-core/lite"]
        );
        h.external(
            "main",
            &cmd(
                "workspace.rename",
                json!({"workspace_id": "ws-1", "label": "y"}),
            ),
        )
        .unwrap();
        let p = sink.take();
        assert_eq!(
            p.sessions.keys().cloned().collect::<Vec<_>>(),
            ["herdr/main"]
        );
    }

    #[tokio::test]
    async fn views_route_with_the_childs_session_name() {
        let h = fake("herdr");
        let k = fake("herdr-core");
        let c = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), k.clone() as Arc<dyn Backend>),
        ])
        .unwrap();
        let rts = c.runtimes().await.unwrap();
        let epoch = rts
            .iter()
            .find(|i| i.backend == kind("herdr") && i.session_name == "lite")
            .unwrap()
            .epoch
            .clone();
        let req = |session: &str| ViewRequest {
            session: session.into(),
            epoch: epoch.clone(),
            target: ViewTarget::Tab("tab-1".into()),
            cols: 80,
            rows: 24,
            terminals: Vec::new(),
            theme: yahui_protocol::terminal::Theme {
                appearance: "light".into(),
                foreground: "#24292f".into(),
                background: "#ffffff".into(),
                palette: Vec::new(),
            },
            client_key: "c1".into(),
        };
        let (tx, _rx) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
        let v = c.open_view(req("herdr/lite"), tx).await.unwrap();
        assert_eq!(v.mode, yahui_protocol::terminal::ViewMode::from("rendered"));
        let views = |b: &FakeBackend| b.control("fake.views", &json!({})).unwrap().unwrap();
        assert_eq!(views(&h)["views"].as_array().unwrap().len(), 1);
        assert_eq!(views(&h)["views"][0]["session"], "lite");
        assert_eq!(views(&k)["views"].as_array().unwrap().len(), 0);
        let (tx, _rx) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
        let e = c.open_view(req("lite"), tx).await.err().unwrap();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
    }

    #[tokio::test]
    async fn a_failing_or_hanging_child_keeps_its_runtimes_stale_and_spares_the_other() {
        let h = fake("herdr");
        let flaky = Arc::new(Flaky {
            inner: fake("herdr-core"),
            fail: AtomicBool::new(false),
            hang: AtomicBool::new(false),
        });
        let c = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), flaky.clone() as Arc<dyn Backend>),
        ])
        .unwrap()
        .with_child_timeout(Duration::from_millis(100));
        let live = |rts: &[RuntimeInfo], k: &str| {
            rts.iter()
                .filter(|i| i.backend == kind(k))
                .map(|i| i.liveness)
                .collect::<Vec<_>>()
        };
        let rts = c.runtimes().await.unwrap();
        assert_eq!(
            live(&rts, "herdr-core"),
            [Liveness::Online, Liveness::Online]
        );

        flaky.fail.store(true, Ordering::SeqCst);
        let rts = c.runtimes().await.unwrap();
        assert_eq!(live(&rts, "herdr"), [Liveness::Online, Liveness::Online]);
        assert_eq!(live(&rts, "herdr-core"), [Liveness::Stale, Liveness::Stale]);

        flaky.fail.store(false, Ordering::SeqCst);
        flaky.hang.store(true, Ordering::SeqCst);
        let rts = c.runtimes().await.unwrap();
        assert_eq!(live(&rts, "herdr"), [Liveness::Online, Liveness::Online]);
        assert_eq!(live(&rts, "herdr-core"), [Liveness::Stale, Liveness::Stale]);

        // A child that never answered contributes nothing; only all failing is an error.
        let never = Arc::new(Flaky {
            inner: fake("herdr-core"),
            fail: AtomicBool::new(true),
            hang: AtomicBool::new(false),
        });
        let c2 = CompositeBackend::new(vec![
            (kind("herdr"), h.clone() as Arc<dyn Backend>),
            (kind("herdr-core"), never.clone() as Arc<dyn Backend>),
        ])
        .unwrap();
        let rts = c2.runtimes().await.unwrap();
        assert!(rts.iter().all(|i| i.backend == kind("herdr")));
        let c3 =
            CompositeBackend::new(vec![(kind("herdr-core"), never as Arc<dyn Backend>)]).unwrap();
        assert!(c3.runtimes().await.is_err());
    }

    #[tokio::test]
    async fn runtimes_of_a_foreign_kind_are_dropped() {
        // A child registered as herdr that reports fake runtimes.
        let c = CompositeBackend::new(vec![(
            kind("herdr"),
            Arc::new(FakeBackend::open(None).unwrap()) as Arc<dyn Backend>,
        )])
        .unwrap();
        assert!(c.runtimes().await.unwrap().is_empty());
    }
}
