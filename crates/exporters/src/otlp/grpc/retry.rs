//! When a request goes out again.

use std::time::Duration;

use tonic::{Code, Response, Status};
use tonic_types::StatusExt as _;

/// One request and three more.
const TRIES: u32 = 4;
/// It doubles with each try.
const FIRST_WAIT: Duration = Duration::from_millis(100);
/// A service cannot make the program wait longer.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// Sends until the service takes it, or until another try has no sense. The caller sets the time limit.
pub(super) async fn until_done<T, F>(once: impl Fn() -> F) -> Result<Response<T>, Status>
where
    F: Future<Output = Result<Response<T>, Status>>,
{
    let mut wait = FIRST_WAIT;
    for _ in 1..TRIES {
        let status = match once().await {
            Ok(answer) => return Ok(answer),
            Err(status) => status,
        };
        let Some(wanted) = wait_of(&status) else {
            return Err(status);
        };
        wait = wait.max(wanted).min(LONGEST_WAIT);
        tokio::time::sleep(wait).await;
        wait *= 2;
    }
    once().await
}

/// How long the service wants the caller to wait. `None`: the same request fails again.
fn wait_of(status: &Status) -> Option<Duration> {
    let wanted = || status.get_details_retry_info()?.retry_delay;
    match status.code() {
        // The specification allows another try only when the service says when.
        Code::ResourceExhausted => wanted(),
        Code::Unavailable
        | Code::Cancelled
        | Code::DeadlineExceeded
        | Code::Aborted
        | Code::OutOfRange
        | Code::DataLoss => Some(wanted().unwrap_or_default()),
        _ => None,
    }
}
