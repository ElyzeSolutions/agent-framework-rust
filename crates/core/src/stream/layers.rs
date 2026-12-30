//! Layers around a stream.

use std::pin::Pin;
use std::task::{Context, Poll};

use agent_framework_types::Result;
use futures_core::Stream;
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

use super::{End, Part, ResponseStream, StreamWatch};
use crate::{BoxFuture, StopToken};

impl<U: Send + 'static, F: Send + 'static> ResponseStream<U, F> {
    /// Adds a watch around the stream. A watch that is added later sees what the earlier ones made.
    pub fn watch(self, mut watch: impl StreamWatch<U, F> + 'static) -> Self {
        let stop = self.stop.clone();
        let mut inner = self;
        Self::generate_with(stop, |out| async move {
            let end = loop {
                match inner.next().await {
                    Some(Ok(update)) => match watch.update(update).await {
                        Ok(update) => out.send(update).await,
                        Err(error) => {
                            // The request must not go on while the watch ends.
                            drop(inner);
                            break Err(error);
                        }
                    },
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

    /// Changes the final answer, or fails with an error in its place. Updates that the reader has do not change.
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

    /// Holds all updates back until the final answer passed the check. When it fails, the reader gets the error and no update.
    pub fn hold(self, check: impl FnOnce(&F) -> Result<()> + Send + 'static) -> Self {
        let stop = self.stop.clone();
        let mut inner = self;
        Self::generate_with(stop, |out| async move {
            let mut updates = Vec::new();
            while let Some(update) = inner.next().await {
                updates.push(update?);
            }
            let response = inner.finish().await?;
            check(&response)?;
            for update in updates {
                out.send(update).await;
            }
            Ok(response)
        })
    }
}

/// Stops the inner stream when another token stops.
pub(super) struct Follow<U, F> {
    inner: BoxStream<'static, Result<Part<U, F>>>,
    /// The token to listen to; none after it stopped.
    other: Option<StopToken>,
    own: StopToken,
}

impl<U, F> Follow<U, F> {
    pub(super) fn new(
        inner: BoxStream<'static, Result<Part<U, F>>>,
        other: StopToken,
        own: StopToken,
    ) -> Self {
        Self {
            inner,
            other: Some(other),
            own,
        }
    }
}

impl<U, F> Stream for Follow<U, F> {
    type Item = Result<Part<U, F>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(other) = &this.other
            && let Poll::Ready(reason) = other.poll_stopped(context)
        {
            this.other = None;
            this.own.stop(reason.as_str());
        }
        this.inner.poll_next_unpin(context)
    }
}
