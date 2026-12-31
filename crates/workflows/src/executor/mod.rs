//! Executors: the nodes of a workflow.

mod aggregate;
mod build;
mod context;
mod handler;
mod host;
mod memory;
mod nested;
mod scope;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Agent, OwnerMark, StateId};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::Span;

use crate::board::{Board, RunFacts};
use crate::{
    AgentView, DataType, DataTypes, DataValue, ErrorDetails, MessageKind, RequestInfo, Workflow,
    WorkflowData, WorkflowEvent, WorkflowMessage,
};
pub use build::ExecutorBuilder;
pub use context::Context;
use handler::{AnswerHandler, Handler};
pub(crate) use handler::{to_error, to_result};
pub use host::Delivery;
pub use memory::Memory;
pub use nested::{SubWorkflow, SubWorkflowRequest, SubWorkflowResponse};
use scope::{Open, Scope};

/// Each error that a handler can give.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The result of a handler. `?` works with each error type.
pub type HandlerResult = Result<(), BoxError>;

/// A node of a workflow: it takes messages, sends messages and yields outputs.
///
/// All clones are the same executor. It handles one message at a time.
///
/// ```
/// use agent_framework_workflows::{Context, Executor};
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let upper = Executor::builder("upper")
///     .on(|text: String, ctx: Context<String>| async move {
///         ctx.send(text.to_uppercase());
///         Ok(())
///     })
///     .build()?;
/// assert_eq!(upper.id(), "upper");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Executor(Arc<Inner>);

struct Inner {
    id: Arc<str>,
    kind: String,
    handlers: Vec<Handler>,
    answers: Vec<AnswerHandler>,
    memories: Vec<(String, Arc<dyn memory::Keep>)>,
    save: Option<build::Save>,
    restore: Option<build::Restore>,
    cancel: Option<build::Cancel>,
    check: Option<build::CheckAnswer>,
    nested: Option<SubWorkflow>,
    forget: Vec<build::Forget>,
    agent: Option<Arc<dyn Agent>>,
    agent_view: Option<AgentView>,
    held_agents: Vec<Arc<dyn Agent>>,
    held_state: Vec<StateId>,
    session: Option<build::FindSession>,
    /// The author says that the handlers remember a caller.
    remembers: bool,
    /// To whom the conversation in the executor belongs.
    owner: OwnerMark,
    lock: Mutex<()>,
    /// Names what the executor remembers between its runs.
    state: StateId,
}

impl Executor {
    /// Starts an executor. The id must be unique in its workflow.
    pub fn builder(id: impl Into<Arc<str>>) -> ExecutorBuilder {
        ExecutorBuilder::new(id)
    }

    /// An executor with one handler.
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn function<M, S, Y, F, R>(id: impl Into<Arc<str>>, handler: F) -> Result<Self>
    where
        M: WorkflowData,
        S: DataTypes,
        Y: DataTypes,
        F: Fn(M, Context<S, Y>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        Self::builder(id)
            .kind("FunctionExecutor")
            .on(handler)
            .build()
    }

    /// The id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub(crate) fn shared_id(&self) -> Arc<str> {
        Arc::clone(&self.0.id)
    }

    /// The name of the kind of executor.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.0.kind
    }

    /// True when both values are the same executor, not only two with the same id.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The types that the handlers take.
    #[must_use]
    pub fn input_types(&self) -> Vec<DataType> {
        let inputs = self.0.handlers.iter().map(|handler| handler.input.clone());
        inputs.collect()
    }

    /// The types of the messages to other executors.
    #[must_use]
    pub fn output_types(&self) -> Vec<DataType> {
        let messages = self.0.handlers.iter().map(|handler| &handler.sends);
        unique(messages.chain(self.0.answers.iter().map(|handler| &handler.sends)))
    }

    /// The types of the outputs of the workflow that this executor yields.
    #[must_use]
    pub fn workflow_output_types(&self) -> Vec<DataType> {
        let outputs = self.0.handlers.iter().map(|handler| &handler.yields);
        unique(outputs.chain(self.0.answers.iter().map(|handler| &handler.yields)))
    }

    /// True when a handler takes the message.
    #[must_use]
    pub fn can_handle(&self, message: &WorkflowMessage) -> bool {
        match message.kind {
            MessageKind::Standard => self.can_take(&message.data),
            MessageKind::Response => self.find_answer(message).is_some(),
        }
    }

    /// True when a handler takes the value as a normal message.
    #[must_use]
    pub fn can_take(&self, data: &DataValue) -> bool {
        self.0.handlers.iter().any(|handler| handler.accepts(data))
    }

    /// True when a handler takes answers of type `answer` to questions of type `question`.
    #[must_use]
    pub fn can_answer(&self, question: &DataType, answer: &DataType) -> bool {
        self.0
            .answers
            .iter()
            .any(|handler| question.fits(&handler.question) && answer.fits(&handler.answer))
    }

    /// The workflow inside, when the executor is a [`SubWorkflow`].
    #[must_use]
    pub fn workflow(&self) -> Option<&Workflow> {
        self.0.nested.as_ref().map(SubWorkflow::workflow)
    }

    /// The agent inside, when the executor is an [`AgentExecutor`](crate::AgentExecutor).
    #[must_use]
    pub fn agent(&self) -> Option<&Arc<dyn Agent>> {
        self.0.agent.as_ref()
    }

    /// All agents that the executor starts, with the ones that its author named with [`ExecutorBuilder::holds_agents`]. The agents of a
    /// workflow inside are not here.
    pub fn agents(&self) -> impl Iterator<Item = &Arc<dyn Agent>> {
        self.0.agent.iter().chain(&self.0.held_agents)
    }

    /// The memories that a run of the executor uses: its own, the ones of its agents, and the ones of a workflow inside. See
    /// [`Agent::state_ids`].
    #[must_use]
    pub fn state_ids(&self) -> Vec<StateId> {
        let mut all = vec![self.0.state.clone()];
        all.extend_from_slice(&self.0.held_state);
        all.extend(self.agents().flat_map(Agent::state_ids));
        all.extend(self.workflow().map_or_default(Workflow::state_ids));
        // Two executors can have one session, and it has the whole conversation.
        let session = self.0.session.as_ref();
        all.extend(session.map(|find| find().owner().state_id()));
        all
    }

    /// The marks of what the executor keeps of a caller: its own memory, and its session, which others can have too. An executor
    /// without an agent and without a conversation has none.
    pub(crate) fn owners(&self) -> Vec<OwnerMark> {
        let session = self.0.session.as_ref().map(|find| find().owner().clone());
        let remembers =
            self.0.remembers || self.agents().next().is_some() || !self.0.forget.is_empty();
        let own = remembers.then(|| self.0.owner.clone());
        own.into_iter().chain(session).collect()
    }

    fn has_answers(&self) -> bool {
        !self.0.answers.is_empty()
    }

    fn takes_answer(&self, question: &DataValue, answer: &DataValue) -> bool {
        let mut handlers = self.0.answers.iter();
        handlers.any(|handler| handler.accepts(question, answer))
    }

    fn find_answer(&self, message: &WorkflowMessage) -> Option<(&AnswerHandler, DataValue)> {
        let question = &message.request.as_ref()?.data;
        let mut handlers = self.0.answers.iter();
        let handler = handlers.find(|handler| handler.accepts(question, &message.data))?;
        Some((handler, question.clone()))
    }

    /// The description of the executor for a person or another program.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let mut json = json!({"id": self.id(), "type": self.kind()});
        if let (Some(workflow), Some(fields)) = (self.workflow(), json.as_object_mut()) {
            fields.insert("workflow".to_owned(), workflow.to_json());
        }
        json
    }

    /// Runs the handler for a message. Its messages and events go to the board.
    pub(crate) async fn execute(
        &self,
        delivery: Delivery,
        board: &Arc<Board>,
        facts: &Arc<RunFacts>,
    ) -> Result<()> {
        // One message at a time: a handler can rely on its own memory.
        let _turn = self.0.lock.lock().await;
        let work = facts.spans().executor(self, &delivery.message);
        let handled = self.handle(delivery, board, facts, work.span());
        work.around(handled).await
    }

    async fn handle(
        &self,
        delivery: Delivery,
        board: &Arc<Board>,
        facts: &Arc<RunFacts>,
        span: Span,
    ) -> Result<()> {
        let Delivery { message, sources } = delivery;
        let request_id = message.request.as_ref().map(|one| one.request_id.clone());
        let scope = Scope::new(self, sources, request_id, board, facts, span);
        let open = Open(Arc::clone(&scope));
        let data = message.data.clone();
        let work = match message.kind {
            MessageKind::Standard => self
                .0
                .handlers
                .iter()
                .find(|handler| handler.accepts(&data))
                .map(|handler| handler.run(data.clone(), Arc::clone(&scope))),
            MessageKind::Response => self
                .find_answer(&message)
                .map(|(handler, question)| handler.run(question, data.clone(), Arc::clone(&scope))),
        };
        let Some(work) = work else {
            let (id, kind) = (self.id(), data.data_type());
            let text = format!("Executor {id} cannot handle message of type {kind}.");
            return Err(Error::new(ErrorKind::Workflow, text));
        };
        scope.emit(WorkflowEvent::ExecutorInvoked {
            executor_id: self.shared_id(),
            data,
        });
        let mut result = to_result(work.await);
        let mut done = scope.close();
        if let Some(done) = &mut done {
            result = done.result(result);
        }
        drop(open);
        board.emit(match &result {
            Ok(()) => WorkflowEvent::ExecutorCompleted {
                executor_id: self.shared_id(),
                data: done.map_or_default(scope::Done::all),
            },
            Err(error) => WorkflowEvent::ExecutorFailed {
                executor_id: self.shared_id(),
                details: ErrorDetails::new(error, facts.is_sensitive()).of(self.id()),
            },
        });
        result
    }

    /// Tells the executor that nobody will answer its request.
    pub(crate) async fn cancel(
        &self,
        request: RequestInfo,
        board: &Arc<Board>,
        facts: &Arc<RunFacts>,
    ) -> Result<()> {
        let Some(cancel) = &self.0.cancel else {
            return Ok(());
        };
        let _turn = self.0.lock.lock().await;
        let request_id = Some(request.request_id.clone());
        let sources = vec![self.id().to_owned()];
        let scope = Scope::new(self, sources, request_id, board, facts, Span::none());
        let _open = Open(Arc::clone(&scope));
        let result = to_result(cancel(request, Context::new(Arc::clone(&scope))).await);
        match scope.close() {
            Some(mut done) => done.result(result),
            None => result,
        }
    }

    /// The own state for a checkpoint. `None` when the executor keeps nothing. The runner calls it; a host with a runner of its own
    /// calls it, too.
    ///
    /// # Errors
    ///
    /// A value has no JSON form, or the function of the author fails.
    pub async fn save_state(&self) -> Result<Option<JsonMap>> {
        let mut values = match &self.0.save {
            Some(save) => to_result(save().await)?,
            None if self.0.memories.is_empty() => return Ok(None),
            None => JsonMap::new(),
        };
        for (name, memory) in &self.0.memories {
            values.insert(name.clone(), memory.save()?);
        }
        Ok(Some(values))
    }

    /// The executor forgets the conversation. So do the ones of a workflow inside of it.
    pub(crate) fn forget(&self) {
        for forget in &self.0.forget {
            forget();
        }
        if let Some(nested) = &self.0.nested {
            nested
                .workflow()
                .graph()
                .executors()
                .iter()
                .for_each(Self::forget);
        }
    }

    /// True when a checkpoint can change the executor.
    pub(crate) fn takes_state(&self) -> bool {
        self.0.restore.is_some() || !self.0.memories.is_empty()
    }

    /// True when a function of the author gives the state.
    pub(crate) fn saves_by_function(&self) -> bool {
        self.0.save.is_some()
    }

    /// Takes the own state of a checkpoint. A value that is not in it stays as it is.
    ///
    /// # Errors
    ///
    /// A value does not have the form that the executor needs.
    pub async fn restore_state(&self, mut values: JsonMap) -> Result<()> {
        for (name, memory) in &self.0.memories {
            if let Some(value) = values.remove(name) {
                memory.restore(value)?;
            }
        }
        match &self.0.restore {
            Some(restore) => to_result(restore(values).await),
            None => Ok(()),
        }
    }
}

fn unique<'a>(all: impl Iterator<Item = &'a Vec<DataType>>) -> Vec<DataType> {
    let mut found = Vec::new();
    for one in all.flatten() {
        if !found.contains(one) {
            found.push(one.clone());
        }
    }
    found
}

impl fmt::Debug for Executor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({})", self.kind(), self.id())
    }
}
