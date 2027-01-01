//! A client of a model.

use std::borrow::Cow;

use agent_framework_transcript::MessageList;
use agent_framework_types::{ChatResponse, ChatResponseUpdate, Error, ErrorKind, Result};

use crate::{BoxFuture, ChatOptions, ModelCallInfo, ResponseStream, StateId, Tool};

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
    /// The memories behind the client that all its requests share, see [`Agent::state_ids`](crate::Agent::state_ids). Only a client that
    /// is an agent, or that is bound to one conversation, has some.
    pub state_ids: Vec<StateId>,
}

type Names = &'static [&'static str];

impl ClientInfo {
    /// The facts about several clients that work as one, for example behind a router.
    ///
    /// The provider, the model and the host are there when all clients have the same one. When one client keeps conversations by
    /// default, all are treated so. When one client has no streams, all count as clients without them. The memories of all clients count,
    /// because each request can reach each of them.
    ///
    /// # Errors
    ///
    /// The clients keep different handles in the session, or continue a conversation with different options. One list must have the
    /// names of all others: a name that is missing there could reach a wrong agent.
    pub fn common<'a>(infos: impl IntoIterator<Item = &'a Self>) -> Result<Self> {
        let infos: Vec<&Self> = infos.into_iter().collect();
        let Some((first, others)) = infos.split_first() else {
            return Ok(Self::default());
        };
        let is_same = |has: fn(&Self, &Self) -> bool| others.iter().all(|it| has(first, it));
        let provider = is_same(|one, two| one.provider == two.provider);
        let model = is_same(|one, two| one.model == two.model);
        let server_address = is_same(|one, two| one.server_address == two.server_address);
        let state_ids = infos.iter().flat_map(|info| &info.state_ids);
        // Each field has its line here, without a copy of the first client: so nobody can forget a new one.
        Ok(Self {
            provider: if provider {
                first.provider.clone()
            } else {
                Cow::default()
            },
            model: first.model.clone().filter(|_| model),
            server_address: first.server_address.clone().filter(|_| server_address),
            stores_by_default: infos.iter().any(|info| info.stores_by_default),
            continuation_options: widest(infos.iter().map(|info| info.continuation_options))?,
            session_keys: widest(infos.iter().map(|info| info.session_keys))?,
            has_no_streams: infos.iter().any(|info| info.has_no_streams),
            state_ids: state_ids.cloned().collect(),
        })
    }
}

/// The list that has the names of all others.
fn widest(lists: impl Iterator<Item = Names> + Clone) -> Result<Names> {
    let widest = lists.clone().max_by_key(|names| names.len());
    let widest = widest.unwrap_or_default();
    if lists.flatten().all(|name| widest.contains(name)) {
        return Ok(widest);
    }
    let text = "The clients keep different names in the session, so they cannot work as one. Use an agent for each of them.";
    Err(Error::new(ErrorKind::InvalidValue, text))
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
