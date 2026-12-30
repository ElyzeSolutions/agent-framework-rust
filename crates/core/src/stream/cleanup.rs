//! Work at the end of a stream, however it ends.

use agent_framework_types::{Error, ErrorKind, Result};

use super::{CLOSED, ResponseStream, StreamWatch};
use crate::{BoxFuture, StopToken};

struct Cleanup {
    work: Option<BoxFuture<'static, Result<()>>>,
    stop: StopToken,
}

impl Cleanup {
    /// True when the stream has this error only because its reader closed it. For the reader that is no error.
    fn is_closed(&self, error: &Error) -> bool {
        error.kind() == ErrorKind::Cancelled
            && self
                .stop
                .reason()
                .is_some_and(|reason| reason.as_str() == CLOSED)
    }
}

impl<U: Send + 'static, F: Send + 'static> StreamWatch<U, F> for Cleanup {
    fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
        Box::pin(async move {
            let Some(work) = self.work.take() else {
                return end;
            };
            let Err(failure) = work.await else {
                return end;
            };
            match end {
                Ok(_) => Err(failure),
                // `close` does not report an error of the kind `Cancelled`, so such a failure goes to the log.
                Err(first) if self.is_closed(&first) && failure.kind() != ErrorKind::Cancelled => {
                    Err(failure)
                }
                Err(first) => {
                    log_second(&failure);
                    Err(first)
                }
            }
        })
    }
}

/// Logs an error that must not take the place of the first one.
pub(super) fn log_second(error: &Error) {
    tracing::warn!(%error, "the cleanup of a stream failed after another error");
}

impl<U: Send + 'static, F: Send + 'static> ResponseStream<U, F> {
    /// Does this work one time when the stream ends: with an answer, with an error, or because its reader closed it.
    ///
    /// The first error counts. The reader gets an error of the work only when nothing else went wrong; else it goes to the log.
    /// Several cleanups run from the inside to the outside, also when one of them fails.
    ///
    /// The answer of this stream exists already when the work starts, and the layers inside have seen it. A layer that must run only
    /// after a good cleanup stands around it.
    ///
    /// A drop has no async code, so a dropped stream drops the work too. For work that must happen in each case, use a value with
    /// its own `Drop`.
    pub fn cleanup(self, work: impl Future<Output = Result<()>> + Send + 'static) -> Self {
        let stop = self.stop.clone();
        self.watch(Cleanup {
            work: Some(Box::pin(work)),
            stop,
        })
    }
}
