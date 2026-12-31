//! Layers around a stream.

use std::pin::Pin;
use std::task::{Context, Poll};

use agent_framework_types::Result;
use futures_core::Stream;
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

use super::{End, Part, ResponseStream, StreamWatch, or_stopped};
use crate::stop::StopWait;
use crate::{BoxFuture, StopToken};

impl<U: Send + 'static, F: Send + 'static> ResponseStream<U, F> {
    /// Adds a watch around the stream. A watch that is added later sees what the earlier ones made.
    ///
    /// When a watch refuses an update, the stream inside of it ends in order: the source first, then each inner watch. A stop ends the
    /// wait of a watch for its update in the same way.
    pub fn watch(self, watch: impl StreamWatch<U, F> + 'static) -> Self {
        let stop = self.stop.clone();
        let outer = stop.clone();
        Self::generate_with(stop, |out| async move {
            // A dropped stream drops the source before the watch, as in each other end.
            let mut watch = watch;
            let mut inner = self;
            let end = loop {
                match inner.next().await {
                    Some(Ok(update)) => {
                        // What a source still sends after a stop is finished work. The watch has the time to keep it.
                        let seen = if outer.is_stopped() {
                            watch.update(update).await
                        } else {
                            or_stopped(watch.update(update), &outer).await
                        };
                        match seen {
                            Ok(update) => out.send(update).await,
                            Err(error) => {
                                inner.abandon(&error).await;
                                break Err(error);
                            }
                        }
                    }
                    Some(Err(error)) => break Err(error),
                    None => break inner.finish().await,
                }
            };
            watch.end(end).await
        })
    }

    /// Changes each update on its way to the reader. The final answer does not change.
    pub fn map_updates(self, change: impl FnMut(U) -> U + Send + 'static) -> Self {
        struct Map<C>(C);
        impl<U, F, C> StreamWatch<U, F> for Map<C>
        where
            U: Send + 'static,
            F: Send + 'static,
            C: FnMut(U) -> U + Send,
        {
            fn update(&mut self, update: U) -> BoxFuture<'_, Result<U>> {
                Box::pin(std::future::ready(Ok((self.0)(update))))
            }
        }
        self.watch(Map(change))
    }

    /// Changes the final answer, or fails with an error in its place. The updates do not change, also not in a stream that a
    /// [`hold`](Self::hold) around it keeps back. To change both, use [`hold_and_change`](Self::hold_and_change).
    pub fn map_response(self, change: impl FnOnce(F) -> Result<F> + Send + 'static) -> Self {
        struct Map<C>(Option<C>);
        impl<U, F, C> StreamWatch<U, F> for Map<C>
        where
            U: Send + 'static,
            F: Send + 'static,
            C: FnOnce(F) -> Result<F> + Send,
        {
            fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
                let change = self.0.take();
                Box::pin(std::future::ready(match change {
                    Some(change) => end.and_then(change),
                    None => end,
                }))
            }
        }
        self.watch(Map(Some(change)))
    }

    /// Changes the types of the updates and of the final answer.
    pub fn convert<V, G>(
        self,
        mut update: impl FnMut(U) -> V + Send + 'static,
        response: impl FnOnce(F) -> G + Send + 'static,
    ) -> ResponseStream<V, G>
    where
        V: Send + 'static,
        G: Send + 'static,
    {
        let mut response = Some(response);
        // What somebody read already goes first.
        let (end, rest) = match self.end {
            End::Open => (None, self.parts),
            End::Final(response) => (Some(Ok(Part::Final(response))), stream::empty().boxed()),
            End::Failed(error) => (Some(Err(error)), stream::empty().boxed()),
        };
        let first = self.first.map(|update| Ok(Part::Update(update)));
        let parts = stream::iter(first.into_iter().chain(end)).chain(rest);
        let parts = parts.filter_map(move |part| {
            std::future::ready(match part {
                Ok(Part::Update(value)) => Some(Ok(Part::Update(update(value)))),
                Ok(Part::Final(value)) => {
                    response.take().map(|change| Ok(Part::Final(change(value))))
                }
                Err(error) => Some(Err(error)),
            })
        });
        ResponseStream::from_parts(parts.boxed(), self.stop)
    }

    /// Changes each update into none, one or several others, and makes a new final answer.
    ///
    /// `finish` gets all new updates and the final answer of this stream. So each layer inside still sees the end, and `finish` can
    /// use either of them. To change the types one by one, [`convert`](Self::convert) is simpler.
    ///
    /// ```
    /// # use agent_framework_core::{ChatStream, ResponseStream, types::Result};
    /// /// Each word on its own, and at the end how many there were.
    /// fn words(stream: ChatStream) -> ResponseStream<String, usize> {
    ///     stream.expand(
    ///         |update| Ok(update.text().split_whitespace().map(str::to_owned).collect::<Vec<_>>()),
    ///         |words, _answer| Ok(words.len()),
    ///     )
    /// }
    /// ```
    pub fn expand<V, G, I>(
        self,
        mut update: impl FnMut(U) -> Result<I> + Send + 'static,
        finish: impl FnOnce(Vec<V>, F) -> Result<G> + Send + 'static,
    ) -> ResponseStream<V, G>
    where
        V: Clone + Send + 'static,
        G: Send + 'static,
        I: IntoIterator<Item = V, IntoIter: Send> + Send,
    {
        let stop = self.stop.clone();
        ResponseStream::generate_with(stop, |out| async move {
            let mut inner = self;
            let mut all = Vec::new();
            while let Some(item) = inner.next().await {
                let made = match update(item?) {
                    Ok(made) => made.into_iter(),
                    Err(error) => {
                        inner.abandon(&error).await;
                        return Err(error);
                    }
                };
                for one in made {
                    all.push(one.clone());
                    out.send(one).await;
                }
            }
            finish(all, inner.finish().await?)
        })
    }

    /// Opens a scope around each step of the source, for example an entered span of `tracing`: then the spans of the request and of
    /// the tools belong to it. The scope ends when its value is dropped, before the reader gets the update.
    ///
    /// A scope that is added later is around the earlier ones, as each other layer.
    pub fn scope<S>(mut self, mut open: impl FnMut() -> S + Send + 'static) -> Self {
        let mut parts = self.parts;
        let scoped = stream::poll_fn(move |context| {
            let _scope = open();
            parts.poll_next_unpin(context)
        });
        self.parts = scoped.boxed();
        self
    }
}

/// Stops the inner stream when another token stops.
pub(super) struct Follow<U, F> {
    inner: BoxStream<'static, Result<Part<U, F>>>,
    /// The token to listen to; none after it stopped.
    other: Option<StopWait>,
    own: StopToken,
}

impl<U, F> Follow<U, F> {
    pub(super) fn new(
        inner: BoxStream<'static, Result<Part<U, F>>>,
        other: &StopToken,
        own: StopToken,
    ) -> Self {
        Self {
            inner,
            other: Some(other.wait()),
            own,
        }
    }
}

impl<U, F> Stream for Follow<U, F> {
    type Item = Result<Part<U, F>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(other) = &mut this.other
            && let Poll::Ready(reason) = other.poll(context)
        {
            this.other = None;
            this.own.stop(reason);
        }
        this.inner.poll_next_unpin(context)
    }
}
