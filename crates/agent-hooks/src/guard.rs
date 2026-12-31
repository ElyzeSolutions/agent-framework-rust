//! Holds a stream back until the hooks saw the whole answer.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ResponseStream, StopToken};

/// What happens at the end of a guarded stream.
pub(crate) trait Check<F>: Send {
    /// Shows the answer to the hooks and gives back what they made of it. A stop of the run ends it.
    fn check(&mut self, answer: F) -> BoxFuture<'_, Result<F>>;

    /// The hooks allowed the answer. It runs to its end, also when somebody stops the run: a save must not stop halfway.
    fn allow(&mut self) -> BoxFuture<'_, Result<()>>;

    /// There is no answer. It gives the error for the reader.
    fn fail(&mut self, error: Error) -> BoxFuture<'_, Error>;
}

/// Reads the whole stream, and gives its reader the answer only after the check allowed it.
///
/// The updates always come from the allowed answer, also when no hook changed it. What the stream sent on its way can say something
/// else than its answer, and the hooks saw only the answer.
pub(crate) fn guard<U, F>(
    stream: ResponseStream<U, F>,
    check: impl Check<F> + 'static,
    to_updates: impl FnOnce(&F) -> Vec<U> + Send + 'static,
) -> ResponseStream<U, F>
where
    U: Send + 'static,
    F: Send + 'static,
{
    let stop = stream.stop_token().clone();
    let outer = stop.clone();
    ResponseStream::generate_with(stop, |out| async move {
        // A dropped run drops its work before it says that it is over.
        let mut check = check;
        let stream = stream;
        let answer = match stream.finish().await {
            Ok(answer) => or_stopped(check.check(answer), &outer).await,
            Err(error) => Err(error),
        };
        let answer = match answer {
            Ok(answer) => check.allow().await.map(|()| answer),
            Err(error) => Err(error),
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => return Err(check.fail(error).await),
        };
        for update in to_updates(&answer) {
            out.send(update).await;
        }
        Ok(answer)
    })
}

/// Waits for the work or for the stop, whichever comes first.
async fn or_stopped<T>(work: impl Future<Output = Result<T>>, stop: &StopToken) -> Result<T> {
    let mut work = pin!(work);
    let mut stopped = pin!(stop.stopped());
    poll_fn(|context| {
        if let Poll::Ready(end) = work.as_mut().poll(context) {
            return Poll::Ready(end);
        }
        stopped.as_mut().poll(context).map(|reason| {
            let text = format!("The work was stopped: {}.", reason.as_str());
            Err(Error::new(ErrorKind::Cancelled, text).with_detail(reason))
        })
    })
    .await
}
