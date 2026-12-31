//! A client of a model.

use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_transcript::MessageList;
use agent_framework_types::{ChatResponse, ChatResponseUpdate, Result};

use crate::{BoxFuture, ChatOptions, ModelCallInfo, ResponseStream, Tool};

/// The answer of a model: updates, and one final answer.
pub type ChatStream = ResponseStream<ChatResponseUpdate, ChatResponse>;

/// How the service sends its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Delivery {
    /// In parts. A reader sees the text at once.
    #[default]
    Streamed,
    /// In one body. The stream has no updates and only the final answer.
    Whole,
}

/// One request to a model.
#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    /// The messages.
    pub messages: MessageList,
    /// The options.
    pub options: ChatOptions,
    /// How the service sends its answer.
    pub delivery: Delivery,
    /// The place of this request in its run.
    pub call: ModelCallInfo,
}

impl ChatRequest {
    /// A request outside of a run.
    pub fn new(messages: impl Into<MessageList>, options: ChatOptions) -> Self {
        Self {
            messages: messages.into(),
            options,
            ..Self::default()
        }
    }

    /// Chooses how the service sends its answer.
    #[must_use]
    pub fn with_delivery(mut self, delivery: Delivery) -> Self {
        self.delivery = delivery;
        self
    }
}

/// Facts about a client that do not change.
#[derive(Debug, Clone, Default)]
pub struct ClientInfo {
    /// The name of the provider for traces, for example `openai`.
    pub provider: Cow<'static, str>,
    /// The model, when a request names none.
    pub model: Option<String>,
    /// The host of the service, for traces.
    pub server_address: Option<String>,
    /// The service keeps the conversation when the option `store` is not set.
    pub stores_by_default: bool,
    /// Options besides `conversation_id` that continue a conversation of the service.
    pub continuation_options: &'static [&'static str],
    /// The keys of a session in which the client keeps handles of its service. They belong to one agent: an agent inside of a tool
    /// never sees them.
    pub session_keys: &'static [&'static str],
    /// The service only gives whole answers. A run that asks for a stream ends with an error before it starts a tool.
    pub has_no_streams: bool,
}

/// Talks to a model.
///
/// There is one method. A caller that wants the whole answer reads the stream to its end with [`ResponseStream::finish`].
pub trait ChatClient: Send + Sync {
    /// Facts about the client.
    fn info(&self) -> &ClientInfo;

    /// Sends one request. Nothing is sent before the first read of the stream, and a dropped stream stops the request.
    ///
    /// The client does not run tools, keeps no history and does not repeat a request after the first part of an answer.
    ///
    /// A caller runs the calls of a complete answer. So a client gives a call for this program only after its provider confirmed the end
    /// of the answer. [`confirm_answer`](crate::confirm_answer) checks it.
    fn respond(&self, request: ChatRequest) -> ChatStream;

    /// The search on the web that the service has, as a tool. `None`: the service has none, or this client does not know it.
    fn web_search_tool(&self) -> Option<Tool> {
        None
    }

    /// Makes a tool of this program the shell that the model knows from its service. The commands still run in this program. `None`:
    /// the service has no such shell.
    ///
    /// # Errors
    ///
    /// The tool cannot be a shell, for example because it has no code.
    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        drop(tool);
        Ok(None)
    }

    /// Ends what the client holds for all requests, and says when that fails. A dropped client ends it without a word, so most
    /// programs need no `close`. A second call does nothing, and the default does nothing at all.
    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A client that several parts share is a client too.
impl<T: ChatClient + ?Sized> ChatClient for Arc<T> {
    fn info(&self) -> &ClientInfo {
        (**self).info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        (**self).respond(request)
    }

    fn web_search_tool(&self) -> Option<Tool> {
        (**self).web_search_tool()
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        (**self).shell_tool(tool)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        (**self).close()
    }
}
