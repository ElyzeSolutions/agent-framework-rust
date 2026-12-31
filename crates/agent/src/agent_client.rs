//! An agent as a model client.

use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, Result,
};
use agent_framework_core::{
    Agent, AgentStream, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo, Delivery,
    RunRequest, Session, Tool,
};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use futures_util::StreamExt as _;
use serde_json::Value;

use crate::{ChatAgent, child_values};

/// The option that continues work of the service. An answer gives it, so the client takes it back.
pub(crate) const TOKEN: &str = "continuation_token";

/// How much of an unknown id an error shows. The id comes from a caller, and it can be very long.
const LONGEST_ID: usize = 80;

/// Makes a [`ChatClient`] of an agent, so that each program that knows a model can use the agent in its place.
///
/// The options of a request are options of the run: they go over the ones of the agent. The agent runs the tools itself, also the tools
/// of the request, and the answer has their calls together with their results.
///
/// **Without a session** the agent keeps nothing. The caller sends the whole conversation each time, and an answer names none.
///
/// **With a session** ([`with_session`](Self::with_session)) the caller sends only what is new. Each answer names the same
/// conversation, and the caller may send this id back. It is an id of this client and not the one of the model service. Two requests at
/// the same time are an error, because a session has one run at a time.
///
/// The client refuses each id that it did not give, so a caller cannot reach another conversation of the model service with the
/// credentials of the program. To go on with such a conversation, set it with [`Session::set_service_id`].
///
/// ```
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::{ChatClient, Session, types::Result};
///
/// # fn example(model: impl ChatClient + 'static) -> Result<()> {
/// let expert = ChatAgent::builder(model).instructions("You know all birds.").build()?;
/// let client = expert.as_client().with_session(Session::new());
/// let guide = ChatAgent::builder(client).name("guide").build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct AgentClient {
    agent: Arc<dyn Agent>,
    /// The model of the agent, when it is a [`ChatAgent`].
    model: Option<Arc<dyn ChatClient>>,
    info: ClientInfo,
    bound: Option<Bound>,
}

/// The one conversation of a client.
#[derive(Clone)]
struct Bound {
    session: Session,
    /// What the caller sees as the id of the conversation.
    id: String,
}

impl AgentClient {
    /// A client of any agent. The agent decides what it does with the options of a request: one on another machine can ignore them.
    ///
    /// For a [`ChatAgent`], [`ChatAgent::as_client`] also passes on what its model can do.
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self::of(Arc::new(agent))
    }

    /// A client of an agent that other parts use too. See [`AgentClient::new`].
    #[must_use]
    pub fn of(agent: Arc<dyn Agent>) -> Self {
        let info = ClientInfo {
            state_ids: agent.state_ids(),
            ..ClientInfo::default()
        };
        Self {
            agent,
            model: None,
            info,
            bound: None,
        }
    }

    pub(crate) fn of_chat_agent(agent: &ChatAgent, provider: Option<&str>) -> Self {
        let model = agent.client();
        let known = model.info();
        let has_token = known.continuation_options.contains(&TOKEN);
        let info = ClientInfo {
            provider: provider.map_or_else(
                || known.provider.clone(),
                |name| Cow::Owned(name.to_owned()),
            ),
            model: agent.options().model.clone(),
            server_address: known.server_address.clone(),
            continuation_options: if has_token { &[TOKEN] } else { &[] },
            has_no_streams: known.has_no_streams,
            state_ids: agent.state_ids(),
            ..ClientInfo::default()
        };
        Self {
            agent: Arc::new(agent.clone()),
            model: Some(Arc::clone(model)),
            info,
            bound: None,
        }
    }

    /// Works with this session in each request. The conversation gets a new id.
    #[must_use]
    pub fn with_session(self, session: Session) -> Self {
        self.bind(session, uuid::Uuid::new_v4().simple().to_string())
    }

    /// Works with this session in each request, and names the conversation with an id of the program.
    ///
    /// # Errors
    ///
    /// The id is blank, so a caller would think that nobody keeps the conversation, or it is a mark of the framework.
    pub fn with_conversation(self, session: Session, id: impl Into<String>) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            let text = "The id of a conversation cannot be blank.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if id == LOCAL_HISTORY_CONVERSATION {
            let text = format!("The id '{id}' is reserved for the framework.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(self.bind(session, id))
    }

    fn bind(mut self, session: Session, id: String) -> Self {
        self.info.stores_by_default = true;
        // All requests go into one conversation, so who uses the client shares it.
        self.info.state_ids.push(session.owner().state_id());
        self.bound = Some(Bound { session, id });
        self
    }

    /// Makes the request of the run.
    fn run_request(&self, request: ChatRequest) -> Result<RunRequest> {
        let mut run = RunRequest::new(request.messages.visible().cloned().collect::<Vec<_>>());
        run.options = request.options;
        self.settle(&mut run.options)?;
        run.session = self.bound.as_ref().map(|bound| bound.session.clone());
        run.values = child_values(&request.call.values);
        run.stop = request.call.stop;
        run.delivery = request.delivery;
        Ok(run)
    }

    /// Takes the way to continue out of the options. The session has the real one.
    fn settle(&self, options: &mut ChatOptions) -> Result<()> {
        if let Some(id) = options.conversation_id.take()
            && !id.trim().is_empty()
        {
            self.check(&id)?;
        }
        let Some(model) = &self.model else {
            return Ok(());
        };
        let others = model.info().continuation_options.iter();
        for name in others.filter(|name| **name != TOKEN) {
            let value = options.extra.remove(*name);
            if value.is_some_and(|value| !is_blank(&value)) {
                let text = format!(
                    "The option '{name}' cannot be used here: this client of an agent does not continue a conversation of the model service. To continue one, set it with `Session::set_service_id` and use `with_session`."
                );
                return Err(Error::new(ErrorKind::ChatClientInvalidRequest, text));
            }
        }
        Ok(())
    }

    /// The text never names the right id: it can reach a caller who only guesses.
    fn check(&self, id: &str) -> Result<()> {
        let shown: String = id.chars().take(LONGEST_ID).collect();
        let text = match &self.bound {
            Some(bound) if bound.id == id => return Ok(()),
            Some(_) => format!(
                "The conversation id '{shown}' is not known to this client of an agent. Send the id of the last answer, or none to go on with the conversation of the client. For another conversation of the model service, set it with `Session::set_service_id` and use `with_session`."
            ),
            None => format!(
                "The conversation id '{shown}' cannot be used: this client of an agent is not bound to a session, so it has no conversation to continue. Send the whole conversation each time, or use `with_session`. To continue a conversation of the model service, set it with `Session::set_service_id` first."
            ),
        };
        Err(Error::new(ErrorKind::ChatClientInvalidRequest, text))
    }

    /// Reads the run, and names the conversation of this client in each part.
    fn answer(&self, mut run: AgentStream, delivery: Delivery) -> ChatStream {
        let id = self.bound.as_ref().map(|bound| bound.id.clone());
        let is_streamed = delivery == Delivery::Streamed;
        // The run ends in order when somebody stops this stream.
        let stop = run.stop_token().clone();
        ChatStream::generate_with(stop, move |out| async move {
            let mut is_silent = true;
            while let Some(update) = run.next().await {
                let mut update = ChatResponseUpdate::from(update?);
                if is_streamed {
                    is_silent = false;
                    update.conversation_id.clone_from(&id);
                    out.send(update).await;
                }
            }
            let answer = ChatResponse {
                conversation_id: id,
                ..run.finish().await?.into()
            };
            // A reader that only looks at the updates must know that the session has the conversation.
            if is_streamed && is_silent && answer.conversation_id.is_some() {
                let mut parts = answer.to_updates();
                if parts.is_empty() {
                    parts.push(ChatResponseUpdate::new(Vec::<Content>::new()));
                }
                for mut part in parts {
                    part.conversation_id.clone_from(&answer.conversation_id);
                    out.send(part).await;
                }
            }
            Ok(answer)
        })
    }
}

/// True for a value that names nothing. Many transports send an empty text for a field that nobody set.
fn is_blank(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty())
}

impl ChatClient for AgentClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let caller = request.call.stop.clone();
        let delivery = request.delivery;
        let run = match self.run_request(request) {
            Ok(run) => self.agent.respond(run),
            Err(error) => return ChatStream::from_error(error),
        };
        let mut stream = self.answer(run, delivery);
        stream.follow(&caller);
        stream
    }

    fn web_search_tool(&self) -> Option<Tool> {
        self.model.as_ref()?.web_search_tool()
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        match &self.model {
            Some(model) => model.shell_tool(tool),
            None => Ok(None),
        }
    }
}
