//! The tokio runtime shared by one client's objects.

use crate::error::FfiError;
use std::future::Future;
use std::sync::Arc;

/// Owns the runtime; shut down in the background when the last object
/// holding it is released (safe on any thread, also inside the runtime).
pub(crate) struct Rt(Option<tokio::runtime::Runtime>);

impl Rt {
    pub(crate) fn new(worker_threads: usize) -> Result<Arc<Rt>, FfiError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(worker_threads.max(1))
            .thread_name("yahui-ffi")
            .enable_all()
            .build()
            .map_err(|e| FfiError::Internal {
                message: format!("cannot start the runtime: {e}"),
            })?;
        Ok(Arc::new(Rt(Some(rt))))
    }

    pub(crate) fn handle(&self) -> &tokio::runtime::Handle {
        self.0
            .as_ref()
            .expect("runtime present until drop")
            .handle()
    }

    /// Runs `f` on the runtime and waits for it from any executor. When the
    /// waiting future is dropped (the caller gave up), `f` is aborted.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        f: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, FfiError> {
        struct AbortOnDrop(tokio::task::AbortHandle);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let h = self.handle().spawn(f);
        let _guard = AbortOnDrop(h.abort_handle());
        h.await.map_err(|e| {
            if e.is_cancelled() {
                FfiError::Shutdown
            } else {
                FfiError::Internal {
                    message: format!("task failed: {e}"),
                }
            }
        })
    }
}

impl Drop for Rt {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            rt.shutdown_background();
        }
    }
}
