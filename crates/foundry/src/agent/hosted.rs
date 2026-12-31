//! The agent for a program, and the way of the hosted handle between its session and the service.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_agent::{AgentTool, ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, JsonMap, Result,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, BoxFuture, ChatContext, ChatOptions, HostNote,
    Middleware, MiddlewareFuture, Next, OwnState, RunLease, RunRequest, Session, StateId,
    StreamWatch, Tool,
};
use serde_json::Value;

use super::{FoundryAgentClient, HOSTED_SESSION, HOSTED_SESSION_KEY, identity};
use crate::project::wrong;

const BODY: &str = "extra_body";

/// An agent of a Foundry project, with functions, providers and middleware of the program.
///
/// A session continues the conversation in the service. For a hosted agent it also has the handle of the machine that the service
/// started, so that the next run finds its files again.
///
/// [`FoundryAgentClient::as_agent`] makes one. A clone is the same agent.
#[derive(Clone, Debug)]
pub struct FoundryAgent {
    agent: ChatAgent,
    client: FoundryAgentClient,
}

impl FoundryAgent {
    pub(super) fn new(
        client: FoundryAgentClient,
        change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder,
    ) -> Result<Self> {
        let builder = ChatAgent::builder(client.clone()).name(client.agent_name());
        let agent = change(builder).build()?;
        check_functions(&agent, &client)?;
        Ok(Self { agent, client })
    }

    /// The client.
    #[must_use]
    pub fn client(&self) -> &FoundryAgentClient {
        &self.client
    }

    /// The settings of the agent on this side: its functions, providers and middleware. A run of this inner agent alone does not
    /// know the hosted handle of its session.
    #[must_use]
    pub fn chat_agent(&self) -> &ChatAgent {
        &self.agent
    }

    /// Starts a tool that gives its work to this agent.
    pub fn as_tool(&self) -> AgentTool {
        AgentTool::new(self.clone())
    }

    /// Makes a conversation that the project keeps, see [`FoundryAgentClient::create_conversation`].
    ///
    /// # Errors
    ///
    /// The project does not answer, or it refuses the request.
    pub async fn create_conversation(&self) -> Result<Session> {
        self.client.create_conversation().await
    }

    /// The same with your own id for the session.
    ///
    /// # Errors
    ///
    /// The project does not answer, or it refuses the request.
    pub async fn create_conversation_with_id(&self, id: impl Into<String>) -> Result<Session> {
        self.client.create_conversation_with_id(id).await
    }
}

/// A program that gives some functions of the definition wants to run them all, so a missing one is a mistake. A program without functions
/// gets the calls and answers them itself.
fn check_functions(agent: &ChatAgent, client: &FoundryAgentClient) -> Result<()> {
    let (Some(definition), true) = (client.known_definition(), agent.tool_sources().is_empty())
    else {
        return Ok(());
    };
    let own = agent.tools();
    if own.is_empty() {
        return Ok(());
    }
    let own: HashSet<_> = own.iter().map(Tool::name).collect();
    let is_function = |tool: &&Value| tool.get("type").is_some_and(|kind| kind == "function");
    let names = definition.tools().iter().filter(is_function);
    let names = names.filter_map(|tool| tool.get("name")?.as_str());
    let missing: Vec<_> = names
        .filter(|name| !own.contains(name))
        .map(|name| format!("Function tool: {name}"))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(wrong(format!(
        "The following prompt agent definition required tools were not provided: {}",
        missing.join(", ")
    )))
}

impl Agent for FoundryAgent {
    fn runs_middleware(&self) -> bool {
        self.agent.runs_middleware()
    }

    fn info(&self) -> &AgentInfo {
        self.agent.info()
    }

    fn tools(&self) -> Vec<Tool> {
        self.agent.tools()
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        let known = self.agent.options().extra.get(BODY);
        let own = request.options.extra.get_mut(BODY);
        // The options of a run take the place of the whole body. Here they only add to it.
        if let (Some(Value::Object(known)), Some(Value::Object(own))) = (known, own) {
            for (key, value) in known {
                own.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        request.middleware = request.middleware.with_chat(Hosted::default());
        // The handle of the machine is in the session, so the whole run holds it, with the middleware of the agent.
        if request.session.is_none() {
            return self.agent.respond(request);
        }
        let agent = self.agent.clone();
        let stop = request.stop.clone();
        let mut stream = AgentStream::from_future(async move {
            let lease = request.take_session()?;
            if let Some(lease) = &lease {
                request.values.typed_mut().insert(lease.for_inner());
            }
            Ok(agent.respond(request).watch(Holds(lease)))
        });
        stream.follow(&stop);
        stream
    }

    fn session_keys(&self) -> Vec<String> {
        self.agent.session_keys()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.agent.approval_keys()
    }

    fn provider_keys(&self) -> Vec<String> {
        self.agent.provider_keys()
    }

    fn history_keys(&self) -> Vec<String> {
        self.agent.history_keys()
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.agent.note(session, note)
    }

    fn keeps_state(&self) -> bool {
        self.agent.keeps_state()
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.agent.state_ids()
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.agent.own_state()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.agent.setup()
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.agent.service_keeps(options)
    }
}

/// Holds the session until the end of the answer, or until the stream is dropped.
struct Holds(Option<RunLease>);

impl StreamWatch<AgentResponseUpdate, AgentResponse> for Holds {
    fn end(&mut self, end: Result<AgentResponse>) -> BoxFuture<'_, Result<AgentResponse>> {
        self.0 = None;
        Box::pin(std::future::ready(end))
    }
}

/// The handle that the service gave in this run. A run without a session needs it too: the next model call must find the same machine.
#[derive(Clone, Default)]
struct Hosted(Arc<Mutex<Option<String>>>);

impl Hosted {
    fn get(&self) -> Option<String> {
        // A panic elsewhere cannot leave half of a text.
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Puts the handle into the body of the request. The one that the service gave in this run wins over the one of the program, and
    /// that one wins over the session.
    fn write(&self, context: &mut ChatContext) -> Result<()> {
        let is_new = self.get();
        let of_session = match &context.session {
            Some(session) if is_new.is_none() => session.get::<Value>(HOSTED_SESSION_KEY)?,
            _ => None,
        };
        let of_session = of_session.as_ref().and_then(Value::as_str);
        let known = of_session.filter(|id| !id.is_empty());
        let (handle, wins) = match (is_new, known) {
            (Some(id), _) => (Value::from(id), true),
            (None, Some(id)) => (Value::from(id), false),
            (None, None) => return Ok(()),
        };
        let body = context.request.options.extra.entry(BODY);
        let body = body.or_insert_with(|| JsonMap::new().into());
        if body.is_null() {
            *body = JsonMap::new().into();
        }
        // The client refuses a body that is no object.
        if let Value::Object(body) = body
            && (wins || !body.contains_key(HOSTED_SESSION))
        {
            body.insert(HOSTED_SESSION.to_owned(), handle);
        }
        Ok(())
    }
}

impl Middleware<ChatContext> for Hosted {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            self.write(context)?;
            identity::write(context)?;
            next.run(context).await?;
            let watch = Keep {
                handle: self.clone(),
                session: context.session.clone(),
            };
            context.change_reply(|reply| reply.watch(watch));
            Ok(())
        })
    }
}

/// Keeps the handle as soon as it arrives, so that a stopped run has it too.
struct Keep {
    handle: Hosted,
    session: Option<Session>,
}

impl Keep {
    fn take(&self, properties: &JsonMap) {
        let id = properties.get(HOSTED_SESSION).and_then(Value::as_str);
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return;
        };
        let mut known = self.handle.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.as_deref() == Some(id) {
            return;
        }
        *known = Some(id.to_owned());
        if let Some(session) = &self.session {
            session.set(HOSTED_SESSION_KEY, Value::from(id));
        }
    }
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Keep {
    fn update(&mut self, update: ChatResponseUpdate) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        if let Some(properties) = &update.additional_properties {
            self.take(properties);
        }
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        if let Ok(answer) = &end {
            self.take(&answer.additional_properties);
        }
        Box::pin(std::future::ready(end))
    }
}
