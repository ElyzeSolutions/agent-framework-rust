//! The middleware around a model call.

mod checks;
mod envelope;
mod history;
mod streams;

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Message, Result};
use agent_framework_core::{ChatContext, ChatOptions, ChatRequest, ChatStream};
use agent_framework_purview::{PurviewChatPolicyMiddleware, PurviewSettings};
use agent_framework_testkit::in_time;
use futures_util::StreamExt as _;

use crate::support::play::{Checks, Passed, pass};

fn guard(checks: &Checks) -> PurviewChatPolicyMiddleware {
    PurviewChatPolicyMiddleware::new(checks.clone(), PurviewSettings::new("Test App"))
}

fn hello() -> ChatContext {
    let options = ChatOptions::default();
    ChatContext::new(ChatRequest::new(vec![Message::user("Hello")], options))
}

/// Calls a model that answers with this stream.
async fn call(
    middleware: PurviewChatPolicyMiddleware,
    context: ChatContext,
    reply: ChatStream,
) -> Passed<ChatContext> {
    let chain = vec![std::sync::Arc::new(middleware) as _];
    pass(chain, context, |context| context.reply = Some(reply)).await
}

fn say(text: &str) -> ChatStream {
    ChatStream::from_response(Message::assistant(text).into())
}

/// A stream of these texts.
fn updates(texts: &[&str]) -> ChatStream {
    let updates: Vec<_> = texts
        .iter()
        .map(|text| Ok(ChatResponseUpdate::text_part(*text)))
        .collect();
    ChatStream::from_updates(futures_util::stream::iter(updates), |all| {
        ChatResponse::from_updates(all)
    })
}

/// A stream that shows one text and ends with another answer.
fn ends_with(text: &str, answer: ChatResponse) -> ChatStream {
    ChatStream::from_response_with(answer, {
        let update = ChatResponseUpdate::text_part(text);
        move |_| vec![update]
    })
}

impl Passed<ChatContext> {
    /// The whole answer.
    async fn answer(mut self) -> Result<ChatResponse> {
        in_time(self.context.reply.take().unwrap().finish()).await
    }

    /// Each update.
    async fn read(mut self) -> Vec<ChatResponseUpdate> {
        let stream = self.context.reply.take().unwrap();
        in_time(stream.map(Result::unwrap).collect()).await
    }

    /// The text that a reader of the stream gets.
    async fn text(self) -> String {
        let updates = self.read().await;
        updates.iter().map(ChatResponseUpdate::text).collect()
    }
}
