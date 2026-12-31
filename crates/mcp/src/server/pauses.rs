//! The clock of a request stands while the server waits for a person or a model.

use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use crate::McpError;

/// Counts what a connection waits for beside its server: the questions of a server with a protocol before 2026-07-28, which asks while a
/// request is open, and new headers of the person.
///
/// Nobody knows which request such a question is for, so the clocks of all requests of the connection stand.
#[derive(Default)]
pub(crate) struct Pauses(watch::Sender<usize>);

/// One of them, until it is dropped.
pub(crate) struct Pause<'a>(&'a Pauses);

impl Drop for Pause<'_> {
    fn drop(&mut self) {
        self.0
            .0
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// The work took longer than this limit.
#[derive(Debug)]
pub(crate) struct TooLate(pub(crate) Duration);

impl Pauses {
    pub(crate) fn start(&self) -> Pause<'_> {
        self.0.send_modify(|count| *count += 1);
        Pause(self)
    }

    /// Gives a request its time limit. The time of the questions does not count.
    pub(crate) async fn in_time<T>(
        &self,
        limit: Option<Duration>,
        work: impl Future<Output = Result<T, McpError>>,
    ) -> Result<T, McpError> {
        let result = self.within(limit, work).await;
        result.unwrap_or_else(|TooLate(limit)| Err(McpError::TimedOut(limit)))
    }

    /// The same for any work.
    pub(crate) async fn within<T>(
        &self,
        limit: Option<Duration>,
        work: impl Future<Output = T>,
    ) -> Result<T, TooLate> {
        let Some(limit) = limit else {
            return Ok(work.await);
        };
        let mut count = self.0.subscribe();
        let mut left = limit;
        let mut work = std::pin::pin!(work);
        loop {
            let start = Instant::now();
            tokio::select! {
                biased;
                result = &mut work => return Ok(result),
                () = until(&mut count, |count| count > 0) => {}
                () = tokio::time::sleep(left) => return Err(TooLate(limit)),
            }
            left = left.saturating_sub(start.elapsed());
            tokio::select! {
                biased;
                result = &mut work => return Ok(result),
                () = until(&mut count, |count| count == 0) => {}
            }
        }
    }
}

async fn until(count: &mut watch::Receiver<usize>, is_reached: impl Fn(usize) -> bool) {
    // It fails only when the connection is gone, and then the work ends too.
    let _ = count.wait_for(|count| is_reached(*count)).await;
}
