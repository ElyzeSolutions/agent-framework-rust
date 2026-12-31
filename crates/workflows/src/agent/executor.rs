//! Makes an executor out of an agent.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Message, Result, Role,
};
use agent_framework_core::{Agent, BoxFuture, Session};
use tracing::{debug, warn};

use super::memory::AgentMemory;
use super::requests;
use super::{AgentExecutorRequest, AgentExecutorResponse, AgentHost};
use crate::{Any, Context, Executor, ExecutorBuilder, WorkflowData, internal_source};

/// The context of an agent executor.
pub type AgentContext = Context<AgentExecutorResponse, (AgentResponse, AgentResponseUpdate)>;

type Filter = Arc<dyn Fn(Vec<Message>) -> Vec<Message> + Send + Sync>;

/// What happens in place of the usual turn of an agent.
type Turn = Arc<dyn Fn(AgentHost, AgentContext) -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// Makes one executor out of an agent.
///
/// The executor takes a text, one or several messages, an [`AgentExecutorRequest`], or the [`AgentExecutorResponse`] of another agent.
/// It yields the answer of the agent, in parts when the reader reads a stream, and sends an [`AgentExecutorResponse`] to the next
/// executors. When the agent asks a person, the workflow asks the outside with the same content and the same id.
///
/// [`WorkflowBuilder`](crate::WorkflowBuilder) takes an agent directly. Use this type to change something.
///
/// ```
/// # use std::sync::Arc;
/// # use agent_framework_core::{Agent, types::Result};
/// # use agent_framework_workflows::{AgentExecutor, Workflow, WorkflowBuilder};
/// # fn example(writer: Arc<dyn Agent>, reviewer: Arc<dyn Agent>) -> Result<Workflow> {
/// let writer = AgentExecutor::new(writer).build()?;
/// let reviewer = AgentExecutor::new(reviewer).last_answer_only().build()?;
/// WorkflowBuilder::new(&writer).edge(&writer, &reviewer).build()
/// # }
/// ```
#[derive(Clone)]
#[must_use]
pub struct AgentExecutor {
    agent: Arc<dyn Agent>,
    id: Option<Arc<str>>,
    session: Option<Session>,
    view: View,
    user_turn_last: bool,
    turn: Option<Turn>,
}

/// How much of the conversation of another agent this agent sees.
#[derive(Clone)]
enum View {
    All,
    LastAnswer,
    Filter(Filter),
}

/// Everything that the handlers share.
pub(super) struct Shared {
    pub(super) id: Arc<str>,
    pub(super) agent: Arc<dyn Agent>,
    memory: Mutex<AgentMemory>,
    view: View,
    user_turn_last: bool,
    pub(super) turn: Option<Turn>,
}

impl AgentExecutor {
    /// Starts an executor around the agent. Its id is the name of the agent, or the id of an agent without a name.
    pub fn new(agent: Arc<dyn Agent>) -> Self {
        Self {
            agent,
            id: None,
            session: None,
            view: View::All,
            user_turn_last: false,
            turn: None,
        }
    }

    /// The id of an executor for this agent when nobody chose one: the name of the agent, or else its id.
    #[must_use]
    pub fn id_of(agent: &dyn Agent) -> Arc<str> {
        let info = agent.info();
        let name = info.name.as_ref().filter(|name| !name.is_empty());
        Arc::clone(name.unwrap_or(&info.id))
    }

    /// Sets the id. Two executors in one workflow cannot have the same.
    pub fn id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = Some(id.into()).filter(|id| !id.is_empty());
        self
    }

    /// Runs the agent in this session. Without one, the executor makes a new session.
    pub fn session(mut self, session: &Session) -> Self {
        self.session = Some(session.clone());
        self
    }

    /// The agent gets only the answer of the agent before it, and not the whole conversation.
    pub fn last_answer_only(mut self) -> Self {
        self.view = View::LastAnswer;
        self
    }

    /// The agent gets what the function makes of the conversation of the agent before it.
    pub fn filter<F>(mut self, filter: F) -> Self
    where
        F: Fn(Vec<Message>) -> Vec<Message> + Send + Sync + 'static,
    {
        self.view = View::Filter(Arc::new(filter));
        self
    }

    /// Adds "please continue." of a user when the messages end with an answer. Some model services need a user message at the end. The
    /// other agents do not see this message.
    pub const fn user_turn_last(mut self) -> Self {
        self.user_turn_last = true;
        self
    }

    /// Calls this function when it is the turn of the agent, in place of the usual turn. That is after a request, and after the last
    /// answer to the questions of the agent.
    ///
    /// The usual turn runs the agent and sends its answer to the next executors. The function decides both itself, see [`AgentHost`].
    pub fn on_turn<F, R>(mut self, turn: F) -> Self
    where
        F: Fn(AgentHost, AgentContext) -> R + Send + Sync + 'static,
        R: Future<Output = Result<()>> + Send + 'static,
    {
        self.turn = Some(Arc::new(move |host, ctx| Box::pin(turn(host, ctx))));
        self
    }

    /// Makes the executor.
    ///
    /// # Errors
    ///
    /// There is no id, and the agent has no name and no id.
    pub fn build(self) -> Result<Executor> {
        self.parts()?.0.build()
    }

    /// Gives the executor before it is ready, to add handlers for more messages, and the host of the agent for these handlers.
    ///
    /// # Errors
    ///
    /// There is no id, and the agent has no name and no id.
    pub fn parts(self) -> Result<(ExecutorBuilder, AgentHost)> {
        let id = self.id.unwrap_or_else(|| Self::id_of(&*self.agent));
        if id.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Agent must have a non-empty name or id or an explicit id must be provided.",
            ));
        }
        let has_own_session = self.session.is_some();
        let shared = Arc::new(Shared {
            id: Arc::clone(&id),
            agent: Arc::clone(&self.agent),
            memory: Mutex::new(AgentMemory::new(self.session.unwrap_or_default())),
            view: self.view,
            user_turn_last: self.user_turn_last,
            turn: self.turn,
        });
        let host = AgentHost(Arc::clone(&shared));
        let (answered, cancelled) = (Arc::clone(&shared), Arc::clone(&shared));
        let (saved, held) = (Arc::clone(&shared), Arc::clone(&shared));
        let build = Executor::builder(id)
            .kind("AgentExecutor")
            .agent(self.agent)
            .session(move || held.memory().session.clone());
        let forgetful = host.clone();
        let build = build.on_forget(move || {
            // The program keeps a session of its own, and knows what it does with it.
            if !has_own_session {
                forgetful.reset();
            }
        });
        let build = on::<AgentExecutorRequest>(build, &shared, |_, input, _| input);
        let build = on::<AgentExecutorResponse>(build, &shared, |shared, input, _| {
            AgentExecutorRequest::new(shared.see(input))
        });
        let build = on::<String>(build, &shared, |shared, input, ctx| {
            shared.warn_about_text(ctx);
            AgentExecutorRequest::new(vec![Message::user(input)])
        });
        let build = on::<Message>(build, &shared, |_, input, _| {
            AgentExecutorRequest::new(vec![input])
        });
        let build = on::<Vec<Message>>(build, &shared, |_, input, _| {
            AgentExecutorRequest::new(input)
        });
        let build = on::<Vec<String>>(build, &shared, |_, input, _| {
            AgentExecutorRequest::new(input.into_iter().map(Message::user).collect())
        });
        let build = build
            .on_answer(
                move |question: Content, answer: Content, ctx: AgentContext| {
                    let shared = Arc::clone(&answered);
                    async move { Ok(AgentHost(shared).answer(&question, answer, &ctx).await?) }
                },
            )
            .check_answers(|request, answer| requests::check(&request.data, answer))
            .on_cancel(move |request, ctx: Context<Any, Any>| {
                let shared = Arc::clone(&cancelled);
                async move {
                    Ok(AgentHost(shared)
                        .cancel(&request.request_id, &ctx.cast())
                        .await?)
                }
            })
            .on_save(move || {
                let state = saved.memory().save();
                async move { Ok(state?) }
            })
            .on_restore(move |state| {
                let restored = AgentMemory::restore(state);
                let result = restored.map(|memory| *shared.memory() = memory);
                async move { Ok(result?) }
            });
        Ok((build, host))
    }
}

/// Adds a handler that turns its input into a request to the agent.
fn on<M: WorkflowData>(
    build: ExecutorBuilder,
    shared: &Arc<Shared>,
    read: fn(&Shared, M, &AgentContext) -> AgentExecutorRequest,
) -> ExecutorBuilder {
    let shared = Arc::clone(shared);
    build.on(move |input: M, ctx: AgentContext| {
        let shared = Arc::clone(&shared);
        async move {
            let request = read(&shared, input, &ctx);
            shared.memory().cache.extend(request.messages);
            if request.should_respond {
                AgentHost(shared).take_turn(&ctx).await?;
            }
            Ok(())
        }
    })
}

impl Shared {
    /// The memory. Nobody holds it over an `await`.
    pub(super) fn memory(&self) -> MutexGuard<'_, AgentMemory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The part of another conversation that the agent gets.
    fn see(&self, prior: AgentExecutorResponse) -> Vec<Message> {
        match &self.view {
            View::All => prior.full_conversation,
            View::LastAnswer => prior.agent_response.messages,
            View::Filter(filter) => filter(prior.full_conversation),
        }
    }

    fn warn_about_text(&self, ctx: &AgentContext) {
        let is_input = *ctx.source_ids() == [internal_source(&self.id)];
        if self.memory().cache.is_empty() && !is_input {
            warn!(
                "AgentExecutor '{}' got a plain text from another executor and knows no earlier message. An executor between two agents \
                 should send AgentExecutorResponse::with_text. A plain text loses the conversation.",
                self.id
            );
        }
    }

    /// The messages for the agent. The added user turn is only for this call.
    pub(super) fn input(&self) -> Vec<Message> {
        let mut messages = self.memory().cache.clone();
        let ends_with_answer = messages.last().map(|last| &last.role) == Some(&Role::ASSISTANT);
        if self.user_turn_last && ends_with_answer {
            debug!(
                "AgentExecutor {}: the messages end with an answer. A user turn is added for this call only.",
                self.id
            );
            messages.push(Message::user("please continue."));
        }
        messages
    }
}

impl fmt::Debug for AgentExecutor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentExecutor")
            .field("agent", self.agent.info())
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
