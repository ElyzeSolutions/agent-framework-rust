//! Streams that show nothing before the answer is safe.

use agent_framework_types::Result;
use futures_util::StreamExt as _;

use super::{Emitter, ResponseStream, cancelled, or_stopped};
use crate::StopToken;

impl<U: Send + 'static, F: Send + 'static> ResponseStream<U, F> {
    /// Holds all updates back until the final answer passed the check. When it fails, the reader gets the error and no update.
    ///
    /// A check of each update is a [`watch`](Self::watch) inside: an error there also means that the reader gets no update.
    /// To put another answer in place, use [`hold_and_change`](Self::hold_and_change).
    pub fn hold(self, check: impl FnOnce(&F) -> Result<()> + Send + 'static) -> Self {
        let stop = self.stop.clone();
        let outer = stop.clone();
        Self::generate_with(stop, |out| async move {
            let (updates, response) = self.read_all().await?;
            check(&response)?;
            replay(&out, updates, &outer).await?;
            Ok(response)
        })
    }

    /// Holds all updates back until `change` saw the final answer. When it fails, the reader gets the error and no update.
    ///
    /// `change` can give another answer. Then `to_updates` makes the updates of it, so the reader never sees a part of the first
    /// answer. With `None`, the answer and its updates stay as they are. A [`watch`](Self::watch) around the result sees the new
    /// updates; add [`hold`](Self::hold) around it when it can refuse one.
    ///
    /// ```
    /// # use agent_framework_core::{ChatStream, types::{ChatResponse, Message, Result}};
    /// fn without_names(stream: ChatStream) -> ChatStream {
    ///     let change = |answer: ChatResponse| async move {
    ///         let text = answer.text();
    ///         let is_safe = !text.contains("Ada");
    ///         Ok((!is_safe).then(|| Message::assistant(text.replace("Ada", "***")).into()))
    ///     };
    ///     stream.hold_and_change(change, ChatResponse::to_updates)
    /// }
    /// ```
    pub fn hold_and_change<C, W>(
        self,
        change: C,
        to_updates: impl FnOnce(&F) -> Vec<U> + Send + 'static,
    ) -> Self
    where
        F: Clone,
        C: FnOnce(F) -> W + Send + 'static,
        W: Future<Output = Result<Option<F>>> + Send,
    {
        let stop = self.stop.clone();
        let outer = stop.clone();
        Self::generate_with(stop, |out| async move {
            let (mut updates, mut response) = self.read_all().await?;
            if let Some(changed) = or_stopped(change(response.clone()), &outer).await? {
                updates = to_updates(&changed);
                response = changed;
            }
            replay(&out, updates, &outer).await?;
            Ok(response)
        })
    }

    async fn read_all(mut self) -> Result<(Vec<U>, F)> {
        let mut updates = Vec::new();
        while let Some(update) = self.next().await {
            updates.push(update?);
        }
        Ok((updates, self.finish().await?))
    }
}

/// Gives the updates that were held back. The answer is complete already, so nothing else sees a stop here.
async fn replay<U>(out: &Emitter<U>, updates: Vec<U>, stop: &StopToken) -> Result<()> {
    let check = || stop.reason().map_or(Ok(()), |it| Err(cancelled(&it)));
    for update in updates {
        check()?;
        out.send(update).await;
    }
    check()
}
