//! The middleware around a run.

mod checks;
mod envelope;
mod history;
mod sessions;
mod shared;
mod streams;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message, Result};
use agent_framework_core::{AgentContext, AgentInfo, AgentStream, RunRequest};
use agent_framework_purview::{PurviewPolicyMiddleware, PurviewSettings};
use agent_framework_testkit::in_time;
use futures_util::StreamExt as _;

use crate::support::play::{Checks, Passed, pass};

fn guard(checks: &Checks) -> PurviewPolicyMiddleware {
    PurviewPolicyMiddleware::new(checks.clone(), PurviewSettings::new("Test App"))
}

fn context(input: Vec<Message>) -> AgentContext {
    AgentContext::new(AgentInfo::default(), RunRequest::new(input))
}

fn hello() -> AgentContext {
    context(vec![Message::user("Hello")])
}

/// Runs an agent that answers with this stream.
async fn run(
    middleware: PurviewPolicyMiddleware,
    context: AgentContext,
    reply: AgentStream,
) -> Passed<AgentContext> {
    let chain = vec![std::sync::Arc::new(middleware) as _];
    pass(chain, context, |context| context.reply = Some(reply)).await
}

fn say(text: &str) -> AgentStream {
    AgentStream::from_response(AgentResponse::new(vec![Message::assistant(text)]))
}

/// A stream of these texts.
fn updates(texts: &[&str]) -> AgentStream {
    let updates: Vec<_> = texts
        .iter()
        .map(|text| Ok(AgentResponseUpdate::text_part(*text)))
        .collect();
    AgentStream::from_updates(futures_util::stream::iter(updates), |all| {
        AgentResponse::from_updates(all)
    })
}

/// A stream that shows one text and ends with another answer.
fn ends_with(text: &str, answer: AgentResponse) -> AgentStream {
    AgentStream::from_response_with(answer, {
        let update = AgentResponseUpdate::text_part(text);
        move |_| vec![update]
    })
}

impl Passed<AgentContext> {
    /// The whole answer.
    async fn answer(mut self) -> Result<AgentResponse> {
        in_time(self.context.reply.take().unwrap().finish()).await
    }

    /// Each update, and then the answer.
    async fn read(mut self) -> (Vec<AgentResponseUpdate>, Result<AgentResponse>) {
        let mut stream = self.context.reply.take().unwrap();
        in_time(async {
            let mut updates = Vec::new();
            while let Some(Ok(update)) = stream.next().await {
                updates.push(update);
            }
            (updates, stream.finish().await)
        })
        .await
    }

    /// The text that a reader of the stream gets.
    async fn text(self) -> String {
        let (updates, _) = self.read().await;
        updates.iter().map(AgentResponseUpdate::text).collect()
    }
}
