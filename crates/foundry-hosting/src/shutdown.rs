//! What happens at the end of a server.

use std::fmt;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Result;
use futures_util::FutureExt as _;

type Handler = Box<dyn FnOnce() -> BoxFuture<'static, Result<()>> + Send>;

/// The steps of the end: the protocols finish their answers, then the program does its work, then the parts of the host close.
///
/// A step that fails does not stop the next ones.
#[derive(Default)]
pub(crate) struct Shutdown {
    drain: Vec<Handler>,
    program: Vec<Handler>,
    cleanup: Vec<Handler>,
}

impl fmt::Debug for Shutdown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Shutdown")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Drain,
    Program,
    Cleanup,
}

impl Shutdown {
    pub(crate) fn add<F>(&mut self, step: Step, handler: impl FnOnce() -> F + Send + 'static)
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let handlers = match step {
            Step::Drain => &mut self.drain,
            Step::Program => &mut self.program,
            Step::Cleanup => &mut self.cleanup,
        };
        handlers.push(Box::new(move || Box::pin(handler())));
    }

    /// Runs all steps. The cleanup has a time of its own, so a slow program cannot take it away.
    pub(crate) async fn run(self, limit: Duration) {
        let work = async {
            for handler in self.drain.into_iter().chain(self.program) {
                call(handler).await;
            }
        };
        if tokio::time::timeout(limit, work).await.is_err() {
            tracing::warn!("the shutdown handlers took too long, so the host closes without them");
        }
        let cleanup = async {
            for handler in self.cleanup {
                call(handler).await;
            }
        };
        if tokio::time::timeout(limit, cleanup).await.is_err() {
            tracing::warn!("the parts of the host did not close in time");
        }
    }
}

async fn call(handler: Handler) {
    let done = AssertUnwindSafe(async move { handler().await })
        .catch_unwind()
        .await;
    match done {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(error = %log_text(&error), "A shutdown handler failed."),
        Err(_) => tracing::error!("A shutdown handler failed. It panicked."),
    }
}
