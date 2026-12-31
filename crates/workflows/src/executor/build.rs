//! Makes an executor out of functions.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Agent, BoxFuture, OwnerMark, Session, StateId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;

use super::handler::{AnswerHandler, Handler};
use super::memory::Keep;
use super::{Context, Executor, HandlerResult, Inner, Memory, SubWorkflow};
use crate::{AgentView, Any, BoxError, DataTypes, DataValue, RequestInfo, WorkflowData};

pub(super) type Save = Box<dyn Fn() -> BoxFuture<'static, Result<JsonMap, BoxError>> + Send + Sync>;
pub(super) type Restore = Box<dyn Fn(JsonMap) -> BoxFuture<'static, HandlerResult> + Send + Sync>;
pub(super) type Cancel =
    Box<dyn Fn(RequestInfo, Context<Any, Any>) -> BoxFuture<'static, HandlerResult> + Send + Sync>;

pub(super) type FindSession = Box<dyn Fn() -> Session + Send + Sync>;

pub(super) type Forget = Box<dyn Fn() + Send + Sync>;

pub(super) type CheckAnswer = Box<dyn Fn(&RequestInfo, &DataValue) -> Result<()> + Send + Sync>;

/// Collects the handlers of an executor, see [`Executor::builder`].
#[must_use]
pub struct ExecutorBuilder {
    inner: Inner,
    error: Option<Error>,
}

impl ExecutorBuilder {
    pub(super) fn new(id: impl Into<Arc<str>>) -> Self {
        let id = id.into();
        let error = id
            .is_empty()
            .then(|| invalid("Executor ID must be a non-empty string.".to_owned()));
        Self {
            inner: Inner {
                id,
                kind: "Executor".to_owned(),
                handlers: Vec::new(),
                answers: Vec::new(),
                memories: Vec::new(),
                save: None,
                restore: None,
                cancel: None,
                check: None,
                nested: None,
                forget: Vec::new(),
                agent: None,
                agent_view: None,
                held_agents: Vec::new(),
                held_state: Vec::new(),
                session: None,
                remembers: false,
                owner: OwnerMark::new(),
                lock: Mutex::new(()),
                state: StateId::new(),
            },
            error,
        }
    }

    /// Adds a handler without the checks for one that an author writes.
    pub(super) fn add(&mut self, handler: Handler) {
        self.inner.handlers.push(handler);
    }

    pub(super) fn add_answer(&mut self, handler: AnswerHandler) {
        self.inner.answers.push(handler);
    }

    /// Says that the executor runs this workflow inside.
    pub(super) fn nest(&mut self, workflow: SubWorkflow) {
        self.inner.nested = Some(workflow);
    }

    /// Says that the executor runs this agent.
    pub(crate) fn agent(mut self, agent: Arc<dyn Agent>) -> Self {
        self.inner.agent = Some(agent);
        self
    }

    /// Says that the executor does nothing else than to run its agent with what this view gives.
    pub(crate) fn agent_view(mut self, view: AgentView) -> Self {
        self.inner.agent_view = Some(view);
        self
    }

    /// Names agents that the handlers start. The executor for an agent does it by itself.
    ///
    /// Nobody can see into a handler. A server asks the executors which agents keep something themselves, so that two people never share
    /// it, and an outer agent asks for the keys that a screen must not write.
    pub fn holds_agents(mut self, agents: impl IntoIterator<Item = Arc<dyn Agent>>) -> Self {
        self.inner.held_agents.extend(agents);
        self
    }

    /// Names memories that the handlers use, for example the ones behind a [`Tool`](agent_framework_core::Tool::state_ids).
    pub fn holds_state(mut self, memories: impl IntoIterator<Item = StateId>) -> Self {
        self.inner.held_state.extend(memories);
        self
    }

    /// Says that the handlers remember what a caller wrote, for example in the shared state. A server then lets only one person use the
    /// workflow. An executor with an agent, or with something to [forget](Self::on_forget), says it by itself.
    pub const fn remembers_caller(mut self) -> Self {
        self.inner.remembers = true;
        self
    }

    /// Says how to find the session in which the agent works now.
    pub(crate) fn session(mut self, find: impl Fn() -> Session + Send + Sync + 'static) -> Self {
        self.inner.session = Some(Box::new(find));
        self
    }

    /// Calls a function when a new conversation begins and the executor must forget the old one, see
    /// [`HistoryKeeper`](crate::HistoryKeeper). It runs before the first message. The executor for an agent does it by itself.
    pub fn on_forget(mut self, forget: impl Fn() + Send + Sync + 'static) -> Self {
        self.inner.forget.push(Box::new(forget));
        self
    }

    fn fail(&mut self, error: Error) {
        self.error.get_or_insert(error);
    }

    /// Adds a handler for the messages of type `M`. The types of the context say what it sends and yields.
    ///
    /// The handler is an async function or a closure: `|text: String, ctx: Context<String>| async move { .. }`.
    pub fn on<M, S, Y, F, R>(mut self, handler: F) -> Self
    where
        M: WorkflowData,
        S: DataTypes,
        Y: DataTypes,
        F: Fn(M, Context<S, Y>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        let handler = Handler::new(handler);
        let known = |other: &Handler| other.type_id == handler.type_id;
        if self.inner.handlers.iter().any(known) {
            let id = &self.inner.id;
            let text = format!("Duplicate handler for type {} in {id}", handler.input);
            self.fail(invalid(text));
        }
        self.inner.handlers.push(handler);
        self
    }

    /// Adds a handler for the answers of type `A` to the questions of type `Q`, see [`Context::ask`].
    pub fn on_answer<Q, A, S, Y, F, R>(mut self, handler: F) -> Self
    where
        Q: WorkflowData,
        A: WorkflowData,
        S: DataTypes,
        Y: DataTypes,
        F: Fn(Q, A, Context<S, Y>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        let handler = AnswerHandler::new(handler);
        let known = |other: &AnswerHandler| other.types == handler.types;
        if self.inner.answers.iter().any(known) {
            let text = format!(
                "Duplicate response handler for request type {} and response type {}",
                handler.question, handler.answer
            );
            self.fail(invalid(text));
        }
        self.inner.answers.push(handler);
        self
    }

    /// Keeps a value of this executor in each checkpoint.
    pub fn keep<T>(mut self, name: impl Into<String>, memory: &Memory<T>) -> Self
    where
        T: Serialize + DeserializeOwned + Send + 'static,
    {
        let memory: Arc<dyn Keep> = Arc::new(memory.clone());
        self.inner.memories.push((name.into(), memory));
        self
    }

    /// Calls a function for more values in each checkpoint. It is for an executor whose state is not a [`Memory`].
    ///
    /// A workflow that worked before also calls it before it restores a checkpoint, to go back when the restore fails.
    pub fn on_save<F, R>(mut self, save: F) -> Self
    where
        F: Fn() -> R + Send + Sync + 'static,
        R: Future<Output = Result<JsonMap, BoxError>> + Send + 'static,
    {
        self.inner.save = Some(Box::new(move || Box::pin(save())));
        self
    }

    /// Calls a function with the values of [`ExecutorBuilder::on_save`] when a checkpoint is restored.
    pub fn on_restore<F, R>(mut self, restore: F) -> Self
    where
        F: Fn(JsonMap) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        self.inner.restore = Some(Box::new(move |values| Box::pin(restore(values))));
        self
    }

    /// Looks at each answer before the workflow takes it. An error refuses all answers of the call, and the requests stay open.
    ///
    /// The type of the answer is good already. Use it for a rule that the type cannot say.
    pub fn check_answers<F>(mut self, check: F) -> Self
    where
        F: Fn(&RequestInfo, &DataValue) -> Result<()> + Send + Sync + 'static,
    {
        self.inner.check = Some(Box::new(check));
        self
    }

    /// Calls a function when the caller takes back an open request of this executor.
    pub fn on_cancel<F, R>(mut self, cancel: F) -> Self
    where
        F: Fn(RequestInfo, Context<Any, Any>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        self.inner.cancel = Some(Box::new(move |request, context| {
            Box::pin(cancel(request, context))
        }));
        self
    }

    /// The name of the kind of executor in the description of the graph. A checkpoint fits only the same kinds.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.inner.kind = kind.into();
        self
    }

    /// Checks and makes the executor.
    ///
    /// # Errors
    ///
    /// The id is empty, there is no handler, or two handlers take the same type.
    pub fn build(self) -> Result<Executor> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if self.inner.handlers.is_empty() && self.inner.answers.is_empty() {
            let id = &self.inner.id;
            return Err(invalid(format!("Executor '{id}' has no handlers defined.")));
        }
        Ok(Executor(Arc::new(self.inner)))
    }
}

impl std::fmt::Debug for ExecutorBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ExecutorBuilder")
            .field(&self.inner.id)
            .finish()
    }
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
