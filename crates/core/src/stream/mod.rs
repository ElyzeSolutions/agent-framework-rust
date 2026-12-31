//! A stream of updates that also gives one final answer.

mod cleanup;
mod emitter;
mod hold;
mod layers;

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use agent_framework_types::{Error, ErrorKind, Result};
use futures_core::Stream;
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

use crate::{BoxFuture, StopReason, StopToken};

pub use emitter::Emitter;
use emitter::{Live, Part};

/// Updates `U`, and one final answer `F` at the end.
///
/// ```no_run
/// # use agent_framework_core::{ChatStream, types::Result};
/// # async fn show(mut stream: ChatStream) -> Result<()> {
/// while let Some(update) = stream.next().await {
///     print!("{}", update?.text());
/// }
/// let answer = stream.finish().await?;
/// # Ok(())
/// # }
/// ```
///
/// - Nothing starts before the first read.
/// - [`finish`](Self::finish) gives the final answer. It reads the rest first, so a caller that wants only the whole answer calls it
///   at once. Both ways run the same code.
/// - A dropped stream stops the request and the tools at once. [`close`](Self::close) stops them in order: each [`StreamWatch`] sees
///   the end.
#[must_use = "a stream does nothing before somebody reads it"]
pub struct ResponseStream<U, F> {
    parts: BoxStream<'static, Result<Part<U, F>>>,
    /// An update that [`ready`](Self::ready) read before the reader asked for it.
    first: Option<U>,
    end: End<F>,
    stop: StopToken,
}

enum End<F> {
    Open,
    Final(F),
    Failed(Error),
}

/// Sees the whole life of a stream in one place: each update, and the end with the answer or with the error.
///
/// A drop has no async code, so a watch that must know about it does its work in its own `Drop`.
pub trait StreamWatch<U: Send + 'static, F: Send + 'static>: Send {
    /// Sees or changes one update before the reader gets it. An error ends the stream, and the reader gets this error.
    fn update(&mut self, update: U) -> BoxFuture<'_, Result<U>> {
        Box::pin(std::future::ready(Ok(update)))
    }

    /// Sees or changes the final answer, or the error. It runs one time.
    ///
    /// It also runs after [`ResponseStream::close`], and when a layer around it fails. Then it gets an error of the kind
    /// `Cancelled` with the detail [`StopReason`], which has the error of that layer. For work that only frees something,
    /// [`ResponseStream::cleanup`] is simpler.
    fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
        Box::pin(std::future::ready(end))
    }
}

impl<U: Send + 'static, F: Send + 'static> ResponseStream<U, F> {
    /// A stream of an async function that sends updates and returns the final answer. When the stream is closed, the function is
    /// dropped where it waits.
    pub fn generate<M, B>(make: M) -> Self
    where
        M: FnOnce(Emitter<U>) -> B + Send + 'static,
        B: Future<Output = Result<F>> + Send + 'static,
    {
        let stop = StopToken::new();
        let live = Live::new(make, Some(stop.clone()));
        Self::from_parts(live.boxed(), stop)
    }

    /// The same as [`generate`](Self::generate), for a function that stops in order by itself when the token stops.
    ///
    /// The stream stops this token itself when its reader closes it, and when a layer around it fails. So give it a token of its
    /// own, and add the token of the caller with [`follow`](Self::follow).
    pub fn generate_with<M, B>(stop: StopToken, make: M) -> Self
    where
        M: FnOnce(Emitter<U>) -> B + Send + 'static,
        B: Future<Output = Result<F>> + Send + 'static,
    {
        Self::from_parts(Live::new(make, None).boxed(), stop)
    }

    /// A stream of updates from elsewhere. `finish` makes the final answer of all of them, after the source is dropped.
    ///
    /// To wrap a `ResponseStream`, use [`expand`](Self::expand): then the inner one also ends in order when this one is closed.
    pub fn from_updates<S, Z>(updates: S, finish: Z) -> Self
    where
        U: Clone,
        S: Stream<Item = Result<U>> + Send + 'static,
        Z: FnOnce(Vec<U>) -> Result<F> + Send + 'static,
    {
        Self::generate(|out| async move {
            let mut all = Vec::new();
            {
                let mut updates = std::pin::pin!(updates);
                while let Some(update) = updates.next().await {
                    let update = update?;
                    all.push(update.clone());
                    out.send(update).await;
                }
            }
            finish(all)
        })
    }

    /// A stream without updates that gives this answer.
    pub fn from_response(response: F) -> Self {
        Self::from_response_with(response, |_| Vec::new())
    }

    /// A stream that gives this answer, cut into updates for a reader who wants them.
    pub fn from_response_with(
        response: F,
        updates: impl FnOnce(&F) -> Vec<U> + Send + 'static,
    ) -> Self {
        Self::generate(|out| async move {
            for update in updates(&response) {
                out.send(update).await;
            }
            Ok(response)
        })
    }

    /// A stream that another call opens at the first read.
    pub fn from_future<O>(open: O) -> Self
    where
        O: Future<Output = Result<Self>> + Send + 'static,
    {
        let stop = StopToken::new();
        let outer = stop.clone();
        Self::generate_with(stop, |out| async move {
            if let Some(reason) = outer.reason() {
                return Err(cancelled(&reason));
            }
            let mut inner = or_stopped(open, &outer).await?;
            inner.follow(&outer);
            while let Some(update) = inner.next().await {
                out.send(update?).await;
            }
            inner.finish().await
        })
    }

    /// A stream that fails at the first read.
    pub fn from_error(error: Error) -> Self {
        Self::from_parts(stream::iter([Err(error)]).boxed(), StopToken::new())
    }

    fn from_parts(parts: BoxStream<'static, Result<Part<U, F>>>, stop: StopToken) -> Self {
        Self {
            parts,
            first: None,
            end: End::Open,
            stop,
        }
    }

    /// The token that closes this stream.
    #[must_use]
    pub fn stop_token(&self) -> &StopToken {
        &self.stop
    }

    /// Closes this stream too when the other token stops.
    pub fn follow(&mut self, other: &StopToken) {
        let parts = std::mem::replace(&mut self.parts, stream::empty().boxed());
        self.parts = layers::Follow::new(parts, other, self.stop.clone()).boxed();
    }

    /// Starts the work and waits for its first part, so a caller knows whether the service accepted the request. The reader still
    /// gets this part.
    ///
    /// # Errors
    ///
    /// The work failed before its first part.
    pub async fn ready(&mut self) -> Result<()> {
        if self.first.is_none()
            && let Some(update) = self.next().await
        {
            self.first = Some(update?);
        }
        Ok(())
    }

    /// The next update; `None` after the last one. A dropped call loses nothing, so it can stand in a `select`.
    ///
    /// A `ResponseStream` is also a `futures_core::Stream`, for the combinators of `futures_util::StreamExt`.
    pub async fn next(&mut self) -> Option<Result<U>> {
        std::future::poll_fn(|context| Pin::new(&mut *self).poll_next(context)).await
    }

    /// Reads the rest and gives the final answer.
    ///
    /// # Errors
    ///
    /// The error that ended the stream, also when the reader got it before.
    pub async fn finish(mut self) -> Result<F> {
        while let Some(update) = self.next().await {
            update?;
        }
        match self.end {
            End::Final(response) => Ok(response),
            End::Failed(error) => Err(error),
            End::Open => Err(Error::new(
                ErrorKind::ChatClientInvalidResponse,
                "The stream ended without a final answer.",
            )),
        }
    }

    /// Stops the stream in order: the source first, then each watch from the inside to the outside. A second call does nothing.
    ///
    /// # Errors
    ///
    /// The source, a watch or a [`cleanup`](Self::cleanup) failed at the end.
    pub async fn close(&mut self) -> Result<()> {
        self.stop_and_drain(StopReason::closed()).await
    }

    /// Ends the stream in order because a layer around it failed with this error. That error counts, not one of the cleanup.
    async fn abandon(mut self, error: &Error) {
        if let Err(second) = self.stop_and_drain(StopReason::from(error)).await {
            cleanup::log_second(&second);
        }
    }

    async fn stop_and_drain(&mut self, reason: impl Into<StopReason>) -> Result<()> {
        if !matches!(self.end, End::Open) {
            return Ok(());
        }
        self.stop.stop(reason);
        let mut result = Ok(());
        while let Some(update) = self.next().await {
            if let Err(error) = update
                && error.kind() != ErrorKind::Cancelled
            {
                result = Err(error);
            }
        }
        result
    }
}

impl<U, F> Unpin for ResponseStream<U, F> {}

impl<U, F> Stream for ResponseStream<U, F> {
    type Item = Result<U>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(update) = this.first.take() {
            return Poll::Ready(Some(Ok(update)));
        }
        if !matches!(this.end, End::Open) {
            return Poll::Ready(None);
        }
        match std::task::ready!(this.parts.poll_next_unpin(context)) {
            Some(Ok(Part::Update(update))) => Poll::Ready(Some(Ok(update))),
            Some(Ok(Part::Final(response))) => {
                this.end = End::Final(response);
                Poll::Ready(None)
            }
            Some(Err(error)) => {
                this.end = End::Failed(error.clone());
                Poll::Ready(Some(Err(error)))
            }
            None => Poll::Ready(None),
        }
    }
}

impl<U, F> fmt::Debug for ResponseStream<U, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.end {
            End::Open => "open",
            End::Final(_) => "final",
            End::Failed(_) => "failed",
        };
        f.debug_tuple("ResponseStream").field(&state).finish()
    }
}

/// The error of a stream that somebody stopped.
fn cancelled(reason: &StopReason) -> Error {
    let text = format!("The work was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason.clone())
}

/// Waits for the future or for the stop, whichever comes first. The future runs at least to its first wait.
pub(crate) async fn or_stopped<T>(
    future: impl Future<Output = Result<T>>,
    stop: &StopToken,
) -> Result<T> {
    let mut future = std::pin::pin!(future);
    let mut wait = stop.wait();
    std::future::poll_fn(|context| {
        if let Poll::Ready(end) = future.as_mut().poll(context) {
            return Poll::Ready(end);
        }
        wait.poll(context).map(|reason| Err(cancelled(&reason)))
    })
    .await
}
