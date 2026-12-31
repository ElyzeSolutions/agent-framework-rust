//! `packages/core/tests/core/test_types.py`: the options and the response streams. The other topics are in the crate of the types.
//!
//! A hook or a gate of Python is a [`StreamWatch`] here, or a layer that [`ResponseStream`] makes. The layers stand in the order in
//! which they run, the first one inside.

mod continuation;
mod logs;
mod options;
mod parse_result;
mod test_response_stream_awaitable_source;
mod test_response_stream_basic_iteration;
mod test_response_stream_cleanup_hooks;
mod test_response_stream_edge_cases;
mod test_response_stream_execution_order;
mod test_response_stream_finalizer;
mod test_response_stream_gates_and_buffering;
mod test_response_stream_map_and_with_finalizer;
mod test_response_stream_result_hooks;
mod test_response_stream_transform_hooks;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{BoxFuture, ChatStream, ResponseStream, StreamWatch};
use futures_util::stream::{self, Stream, StreamExt as _};

/// Texts that join to one text.
type Texts = ResponseStream<String, String>;

/// `_generate_updates` of Python.
fn updates(count: usize) -> impl Stream<Item = Result<ChatResponseUpdate>> + Send + 'static {
    let update = |number| Ok(ChatResponseUpdate::text_part(format!("update_{number}")));
    stream::iter((0..count).map(update))
}

/// `_combine_updates` of Python.
fn combine(updates: Vec<ChatResponseUpdate>) -> Result<ChatResponse> {
    ChatResponse::from_updates(updates)
}

fn numbered(count: usize) -> ChatStream {
    ResponseStream::from_updates(updates(count), combine)
}

fn answer(text: impl Into<String>) -> ChatResponse {
    Message::assistant(text.into()).into()
}

/// The same update with its text in capital letters.
fn upper(update: ChatResponseUpdate) -> ChatResponseUpdate {
    let text = update.text().to_uppercase();
    ChatResponseUpdate {
        role: update.role,
        ..ChatResponseUpdate::text_part(text)
    }
}

fn some_texts(texts: &[&str]) -> impl Stream<Item = Result<String>> + Send + 'static {
    let texts: Vec<_> = texts.iter().map(|text| Ok((*text).to_owned())).collect();
    stream::iter(texts)
}

/// These texts, and the joined text at the end.
fn joined(texts: &[&str]) -> Texts {
    ResponseStream::from_updates(some_texts(texts), |all| Ok(all.concat()))
}

/// The rest of the updates.
async fn read<U: Send + 'static, F: Send + 'static>(
    stream: &mut ResponseStream<U, F>,
) -> Result<Vec<U>> {
    let mut all = Vec::new();
    while let Some(update) = within(stream.next()).await {
        all.push(update?);
    }
    Ok(all)
}

/// The texts of the rest of the updates.
async fn read_texts(stream: &mut ChatStream) -> Vec<String> {
    let updates = read(stream).await.unwrap();
    updates.iter().map(ChatResponseUpdate::text).collect()
}

/// A test that waits for ever fails.
async fn within<T>(work: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, work).await.unwrap()
}

fn failure(text: &str) -> Error {
    Error::other(text)
}

fn cancelled() -> Error {
    Error::new(ErrorKind::Cancelled, "cancelled")
}

/// What happened, in order.
#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<String>>>);

impl Events {
    fn add(&self, event: impl Into<String>) {
        self.0.lock().unwrap().push(event.into());
    }

    fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Adds an event when the value is dropped.
    fn at_drop(&self, event: &'static str) -> AtDrop {
        AtDrop(self.clone(), event)
    }

    /// Work for a cleanup that adds an event.
    fn later(&self, event: &'static str) -> impl Future<Output = Result<()>> + Send + 'static {
        let events = self.clone();
        async move {
            events.add(event);
            Ok(())
        }
    }

    /// The same, and then the work fails.
    fn later_fail(
        &self,
        event: &'static str,
        error: Error,
    ) -> impl Future<Output = Result<()>> + Send + 'static {
        let work = self.later(event);
        async move {
            work.await?;
            Err(error)
        }
    }

    /// The same updates. The event `iterator` comes when the source is closed.
    fn source<U: Send + 'static>(
        &self,
        source: impl Stream<Item = Result<U>> + Send + 'static,
    ) -> impl Stream<Item = Result<U>> + Send + 'static {
        let guard = self.at_drop("iterator");
        source.map(move |update| {
            let _ = &guard;
            update
        })
    }
}

struct AtDrop(Events, &'static str);

impl Drop for AtDrop {
    fn drop(&mut self) {
        self.0.add(self.1);
    }
}

/// A watch that does something with each update.
struct OnUpdate<C>(C);

impl<U, F, C, W> StreamWatch<U, F> for OnUpdate<C>
where
    U: Send + 'static,
    F: Send + 'static,
    C: FnMut(U) -> W + Send,
    W: Future<Output = Result<U>> + Send + 'static,
{
    fn update(&mut self, update: U) -> BoxFuture<'_, Result<U>> {
        Box::pin((self.0)(update))
    }
}

/// A watch that does something with the final answer.
struct OnAnswer<C>(Option<C>);

impl<C> OnAnswer<C> {
    fn new(work: C) -> Self {
        Self(Some(work))
    }
}

impl<U, F, C, W> StreamWatch<U, F> for OnAnswer<C>
where
    U: Send + 'static,
    F: Send + 'static,
    C: FnOnce(F) -> W + Send,
    W: Future<Output = Result<F>> + Send + 'static,
{
    fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
        let work = self.0.take().unwrap();
        Box::pin(async move { work(end?).await })
    }
}

/// A watch that only looks. Python has hooks for it that return `None`.
struct Look(Events);

impl<U: Send + 'static, F: Send + 'static> StreamWatch<U, F> for Look {
    fn update(&mut self, update: U) -> BoxFuture<'_, Result<U>> {
        self.0.add("update");
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
        self.0.add("end");
        Box::pin(std::future::ready(end))
    }
}
