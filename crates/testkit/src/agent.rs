//! A small agent around the tool loop.

use std::sync::Arc;

use agent_framework_core::transcript::{MessageList, Origin, Transcript};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    Agent, AgentContext, AgentInfo, AgentStream, BoxFuture, ChatClient, ChatOptions, Delivery,
    Endpoint, Halt, IntoMessages, MiddlewareFuture, MiddlewareSet, Next, RunRequest, Session,
    StreamWatch, Tool,
};
use agent_framework_engine::{LoopConfig, LoopRequest, RunSession, ToolLoop};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::{FakeClient, in_time, options};

/// The place of the history in the session.
const HISTORY: &str = "test_history";

/// An agent that keeps its history in the session. All agent middleware goes around the load and the save of the history.
#[derive(Clone)]
pub struct FakeAgent {
    info: AgentInfo,
    inner: Arc<Inner>,
}

#[derive(Clone)]
struct Inner {
    client: Arc<dyn ChatClient>,
    options: ChatOptions,
    config: LoopConfig,
    middleware: MiddlewareSet,
}

/// What one run of an agent gave.
pub struct AgentPlayed {
    /// The updates. They are empty without a stream.
    pub updates: Vec<AgentResponseUpdate>,
    /// The end of the run.
    pub end: Result<AgentResponse>,
}

impl FakeAgent {
    /// An agent with this model and these tools.
    #[must_use]
    pub fn new(client: &FakeClient, tools: &[Tool]) -> Self {
        Self {
            info: AgentInfo::default(),
            inner: Arc::new(Inner {
                client: Arc::new(client.clone()),
                options: options(tools),
                config: LoopConfig::default(),
                middleware: MiddlewareSet::new(),
            }),
        }
    }

    /// Changes the settings of the loop.
    #[must_use]
    pub fn config(mut self, change: impl FnOnce(&mut LoopConfig)) -> Self {
        change(&mut Arc::make_mut(&mut self.inner).config);
        self
    }

    /// Adds middleware.
    #[must_use]
    pub fn middleware(mut self, middleware: MiddlewareSet) -> Self {
        let inner = Arc::make_mut(&mut self.inner);
        inner.middleware.extend(middleware);
        self
    }

    /// Runs one turn with this session.
    pub async fn play(
        &self,
        input: impl IntoMessages,
        session: &Session,
        is_streamed: bool,
    ) -> AgentPlayed {
        let mut request = RunRequest::new(input);
        request.session = Some(session.clone());
        self.play_request(request, is_streamed).await
    }

    /// Runs one turn with this request.
    pub async fn play_request(&self, request: RunRequest, is_streamed: bool) -> AgentPlayed {
        play_agent(self, request, is_streamed).await
    }
}

/// Runs an agent one time and reads all that it gives.
pub async fn play_agent(
    agent: &dyn Agent,
    mut request: RunRequest,
    is_streamed: bool,
) -> AgentPlayed {
    request.delivery = if is_streamed {
        Delivery::Streamed
    } else {
        Delivery::Whole
    };
    let mut stream = agent.respond(request);
    let mut updates = Vec::new();
    let end = in_time(async {
        while let Some(update) = stream.next().await {
            updates.push(update?);
        }
        stream.finish().await
    });
    let end = end.await;
    AgentPlayed { updates, end }
}

impl AgentPlayed {
    /// The answer.
    ///
    /// # Panics
    ///
    /// The run failed.
    #[must_use]
    pub fn response(&self) -> &AgentResponse {
        match &self.end {
            Ok(response) => response,
            #[expect(clippy::panic, reason = "only tests call this")]
            Err(error) => panic!("the run failed: {error}"),
        }
    }

    /// The parts that a person or the host must answer.
    #[must_use]
    pub fn requests(&self) -> Vec<Content> {
        self.response().user_input_requests().cloned().collect()
    }

    /// The type names of the parts of each update that has one.
    #[must_use]
    pub fn kinds(&self) -> Vec<Vec<&str>> {
        let updates = self.updates.iter().map(|update| &update.contents);
        let updates = updates.filter(|contents| !contents.is_empty());
        updates
            .map(|contents| contents.iter().map(Content::type_name).collect())
            .collect()
    }
}

/// The messages that a [`FakeAgent`] keeps in this session.
///
/// # Panics
///
/// The session is damaged.
#[must_use]
#[expect(clippy::expect_used, reason = "only tests call this")]
pub fn history(session: &Session) -> Vec<Message> {
    let history = session.get(HISTORY);
    history
        .expect("the history must be readable")
        .unwrap_or_default()
}

impl Agent for FakeAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let mut context = AgentContext::new(self.info.clone(), request);
        let inner = Arc::clone(&self.inner);
        AgentStream::from_future(async move {
            let next = Next::new(&inner.middleware.agent, &*inner);
            match next.run(&mut context).await {
                Ok(()) | Err(Halt::Stop) => {}
                Err(Halt::Fail(error)) => return Err(error),
            }
            let no_reply = || Error::new(ErrorKind::Agent, "The agent gave no reply.");
            context.reply.ok_or_else(no_reply)
        })
    }
}

impl Endpoint<AgentContext> for Inner {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            let request = &context.request;
            let mut options = self.options.clone();
            let mut conversation = Transcript::new();
            if let Some(session) = &request.session {
                let service = session.service_id();
                options.conversation_id = service
                    .and_then(|id| id.as_str().map(str::to_owned))
                    .or(options.conversation_id);
                if options.conversation_id.is_none() {
                    let source: Arc<str> = Arc::from(HISTORY);
                    for message in history(session) {
                        conversation.push(message, Origin::History(Arc::clone(&source)));
                    }
                }
            }
            for message in &request.input {
                conversation.push(message.clone(), Origin::Input);
            }
            let messages: MessageList = conversation.for_call();
            let mut inner = LoopRequest::new(messages, options);
            inner.delivery = request.delivery;
            inner.stop = request.stop.clone();
            inner.middleware = self.middleware.clone();
            inner.middleware.extend(request.middleware.clone());
            if let Some(session) = &request.session {
                inner.session = RunSession::Caller(session.clone());
            }
            let save = Save {
                session: request.session.clone(),
                input: request.input.clone(),
            };
            let tool_loop = ToolLoop::from_shared(Arc::clone(&self.client), self.config.clone())?;
            let stream = tool_loop.run(inner);
            let stream = stream.convert(AgentResponseUpdate::from, |answer| {
                AgentResponse::from(answer.response)
            });
            context.reply = Some(stream.watch(save));
            Ok(())
        })
    }

    fn shared(&self) -> Option<Arc<dyn Endpoint<AgentContext>>> {
        Some(Arc::new(self.clone()))
    }
}

/// Writes the input and the answer of a good run into the history.
struct Save {
    session: Option<Session>,
    input: Vec<Message>,
}

impl StreamWatch<AgentResponseUpdate, AgentResponse> for Save {
    fn end(&mut self, end: Result<AgentResponse>) -> BoxFuture<'_, Result<AgentResponse>> {
        Box::pin(async move {
            let response = end?;
            if let Some(session) = &self.session {
                let new = self.input.iter().chain(&response.messages).cloned();
                session.update(HISTORY, |history: &mut Vec<Message>| history.extend(new))?;
            }
            Ok(response)
        })
    }
}

/// The session as another process reads it.
///
/// # Panics
///
/// The session cannot be saved.
#[must_use]
#[expect(clippy::expect_used, reason = "only tests call this")]
pub fn restored(session: &Session) -> Session {
    let saved = json!(session).to_string();
    serde_json::from_str(&saved).expect("the session must be readable")
}
