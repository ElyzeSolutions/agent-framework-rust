//! The Chat Completions API without a web framework.

use std::pin::Pin;
use std::task::{Context, Poll};

use agent_framework_core::types::{Error, JsonMap, Result};
use agent_framework_core::{AgentStream, StopToken};
use agent_framework_hosting::{
    AgentState, HostError, HostResult, OpenSession, Outlet, Owner, Work, unless_stopped,
};
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt as _};
use serde_json::Value;

use super::{
    ChatCompletionsRun, CompletionChunks, CompletionEvent, CompletionHead, chat_completions_to_run,
    completion_from_run,
};
use crate::AllowedOptions;

/// What the server gives for a request.
#[derive(Debug)]
pub enum ChatCompletionsReply {
    /// The whole answer.
    Done(Value),
    /// The answer in chunks. When the caller drops them, the run stops.
    Events(CompletionReader),
}

/// The chunks of an answer.
pub struct CompletionReader(BoxStream<'static, CompletionEvent>);

impl std::fmt::Debug for CompletionReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CompletionReader")
    }
}

impl Stream for CompletionReader {
    type Item = CompletionEvent;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_next_unpin(context)
    }
}

/// Answers requests with an agent, as the service of OpenAI does. A clone is the same server.
///
/// The server keeps nothing: each run has a new session for its [`Owner`], which goes away after it. A run stops when its caller
/// goes away.
#[derive(Debug, Clone)]
pub struct ChatCompletionsServer {
    agent: AgentState,
    allowed: AllowedOptions,
}

impl ChatCompletionsServer {
    /// This agent answers all requests.
    #[must_use]
    pub fn new(agent: AgentState) -> Self {
        Self {
            agent,
            allowed: AllowedOptions::default(),
        }
    }

    /// The options of a caller that reach the run. Call it before the first request.
    #[must_use]
    pub fn allowed(mut self, allowed: AllowedOptions) -> Self {
        self.allowed = allowed;
        self
    }

    /// Answers a request.
    ///
    /// # Errors
    ///
    /// The request has a mistake, or the run failed before the caller got a chunk. The error is for the caller.
    pub async fn create(&self, owner: &Owner, body: &JsonMap) -> HostResult<ChatCompletionsReply> {
        let failed = |error: Error| HostError::from_run(&error);
        let run = chat_completions_to_run(body, &self.allowed)?;
        let text = |field: &str| {
            let text = body.get(field).and_then(Value::as_str);
            text.filter(|text| !text.is_empty())
        };
        let mut head = CompletionHead::new(text("model").unwrap_or(self.agent.name()));
        if let Some(tier) = text("service_tier").filter(|_| self.allowed.allows("service_tier")) {
            tier.clone_into(&mut head.service_tier);
        }
        let stop = StopToken::new();
        let session = self.agent.passing(owner).map_err(failed)?;
        if run.stream {
            return Ok(ChatCompletionsReply::Events(
                self.chunks(run, head, session, stop),
            ));
        }
        let agent = self.agent.agent().await.map_err(failed)?;
        // The run has a task of its own, so its tools can end in order when the caller goes away.
        let mut work = Work::start(stop.clone(), |out| async move {
            let read = async |run: AgentStream| completion_from_run(&run.finish().await?, &head);
            let end = session.run(&*agent, run.into(), &stop, read).await;
            out.send(end).await;
        });
        let end = work.next().await;
        let answer = end.ok_or_else(HostError::internal)?.and_then(|end| end);
        Ok(ChatCompletionsReply::Done(answer.map_err(failed)?))
    }

    fn chunks(
        &self,
        run: ChatCompletionsRun,
        head: CompletionHead,
        session: OpenSession,
        stop: StopToken,
    ) -> CompletionReader {
        let agent = self.agent.clone();
        let mut chunks = CompletionChunks::new(head, run.include_usage);
        let work = Work::start(stop.clone(), |out| async move {
            out.send(chunks.start()).await;
            let end = async {
                let agent = unless_stopped(&stop, agent.agent()).await?;
                let read = async |run: AgentStream| follow(run, &mut chunks, &out).await;
                session.run(&*agent, run.into(), &stop, read).await
            };
            if let Err(error) = end.await {
                out.send(CompletionEvent::Failed(HostError::from_run(&error)))
                    .await;
            }
        });
        let events = work.map(|event| {
            event.unwrap_or_else(|error| CompletionEvent::Failed(HostError::from_run(&error)))
        });
        CompletionReader(events.boxed())
    }
}

async fn follow(
    mut run: AgentStream,
    chunks: &mut CompletionChunks,
    out: &Outlet<CompletionEvent>,
) -> Result<()> {
    while let Some(update) = run.next().await {
        for event in chunks.update(&update?)? {
            out.send(event).await;
        }
    }
    let answer = run.finish().await?;
    for event in chunks.finish(&answer)? {
        out.send(event).await;
    }
    Ok(())
}
