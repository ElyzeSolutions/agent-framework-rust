//! Ends work when somebody asks for it.

use std::pin::pin;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{StopReason, StopToken};
use futures_util::future::{Either, select};

/// Works until the end, or until the stop. Then the work is dropped and the error has the kind `Cancelled`.
pub(crate) async fn until_stopped<T>(
    stop: &StopToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    // The stop comes first, so work does not start after it.
    let reason = match select(pin!(stop.stopped()), pin!(work)).await {
        Either::Left((reason, _)) => reason,
        Either::Right((result, _)) => return result,
    };
    Err(stopped(reason))
}

/// Fails after the stop.
pub(crate) fn ensure_running(stop: &StopToken) -> Result<()> {
    stop.reason().map_or(Ok(()), |reason| Err(stopped(reason)))
}

fn stopped(reason: StopReason) -> Error {
    let text = format!("The evaluation was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason)
}
