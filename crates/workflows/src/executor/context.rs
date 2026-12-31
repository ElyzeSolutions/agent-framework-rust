//! What a handler can do.

use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, ChatOptions, Tool, Values};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::scope::Scope;
use crate::agent::RUN_VALUES;
use crate::board::ChooseOptions;
use crate::event::reserved;
use crate::{
    Carries, DataType, DataTypes, DataValue, EventOrigin, RunValues, WorkflowData, WorkflowEvent,
};

/// The door of a handler to the workflow.
///
/// `Sends` are the types of the messages to other executors, `Yields` the types of the outputs. The compiler checks both, and the
/// graph uses them to check its edges. A set is one type, a tuple, `()` for none, or [`Any`](crate::Any).
///
/// The context works only while the handler runs. A task that a handler left behind cannot change the workflow any more.
pub struct Context<Sends = (), Yields = ()> {
    scope: Arc<Scope>,
    types: PhantomData<fn() -> (Sends, Yields)>,
}

impl<S, Y> Clone for Context<S, Y> {
    fn clone(&self) -> Self {
        Self::new(Arc::clone(&self.scope))
    }
}

impl<S, Y> std::fmt::Debug for Context<S, Y> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Context")
            .field(&self.scope.executor_id())
            .finish()
    }
}

impl<S, Y> Context<S, Y> {
    pub(super) fn new(scope: Arc<Scope>) -> Self {
        Self {
            scope,
            types: PhantomData,
        }
    }

    /// The executor of this handler.
    #[must_use]
    pub fn executor_id(&self) -> &str {
        self.scope.executor_id()
    }

    /// Sends a message along all edges of this executor. It arrives in the next round.
    pub fn send<T: WorkflowData, Place>(&self, message: T)
    where
        S: Carries<T, Place>,
    {
        self.scope.send(message.into_value(), None);
    }

    /// Sends a message to one executor. An edge must lead to it.
    pub fn send_to<T: WorkflowData, Place>(&self, target_id: impl Into<String>, message: T)
    where
        S: Carries<T, Place>,
    {
        self.scope
            .send(message.into_value(), Some(target_id.into()));
    }

    /// Yields an output of the workflow.
    pub fn output<T: WorkflowData, Place>(&self, output: T)
    where
        Y: Carries<T, Place>,
    {
        self.scope.output(output.into_value());
    }

    /// Shows an own event to the reader of the run. A name of the framework, such as `status`, becomes a warning.
    pub fn emit(&self, name: impl Into<String>, data: impl WorkflowData) {
        let name = name.into();
        if let Some(purpose) = reserved(&name) {
            let id = self.executor_id();
            let text = format!(
                "Executor '{id}' attempted to emit a '{name}' event, which is reserved for {purpose}. The event was ignored."
            );
            // Safe in a log: `text` has only the names of the executor and of the event.
            tracing::warn!("{text}");
            self.warn(text);
            return;
        }
        self.scope.emit(WorkflowEvent::Custom {
            name,
            executor_id: self.scope.shared_id(),
            data: data.into_value(),
        });
    }

    /// Ends the run after this round. All that this round gave counts, and what waits goes away: messages, open requests, and the
    /// messages that a fan-in collected. In an inner workflow it ends the outer run, too.
    pub fn halt(&self) {
        self.scope.halt();
    }

    /// Shows a warning to the reader of the run.
    pub fn warn(&self, message: impl Into<String>) {
        self.scope.emit(WorkflowEvent::Warning {
            message: message.into(),
            origin: EventOrigin::Executor,
        });
    }

    /// Shows an output of an inner workflow as progress of this executor.
    pub(crate) fn show_progress(&self, data: DataValue) {
        let executor_id = self.scope.shared_id();
        self.scope
            .emit(WorkflowEvent::Intermediate { executor_id, data });
    }

    /// Asks the outside, for example a person. The answer goes to the handler for the types `Q` and `A` of this executor. The
    /// workflow can end and run again in another process before the answer comes. Returns the id of the request.
    pub fn ask<Q: WorkflowData, A: WorkflowData>(&self, question: Q) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.ask_with_id::<Q, A>(&id, question);
        id
    }

    /// Asks the outside with an id of your own. The id must be new: when a request with this id is open, the handler fails at its end,
    /// and the open request stays as it is.
    pub fn ask_with_id<Q: WorkflowData, A: WorkflowData>(&self, id: &str, question: Q) {
        self.scope.ask(id, question.into_value(), A::data_type());
    }

    /// Like [`Context::ask_with_id`], for types that are known only at run time.
    pub fn ask_value(&self, id: &str, question: DataValue, answer: DataType) {
        self.scope.ask(id, question, answer);
    }

    /// True when a request with this id waits for its answer.
    pub(crate) fn is_open_request(&self, id: &str) -> bool {
        self.scope.is_open(id)
    }

    /// The request that this handler answers.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.scope.request_id()
    }

    /// The executors that sent the message. A fan-in has several.
    #[must_use]
    pub fn source_ids(&self) -> &[String] {
        self.scope.source_ids()
    }

    /// The one executor that sent the message.
    ///
    /// # Errors
    ///
    /// The message comes from several executors.
    pub fn source_id(&self) -> Result<&str> {
        match self.source_ids() {
            [only] => Ok(only),
            _ => Err(Error::new(
                ErrorKind::Workflow,
                "Cannot get source executor ID when there are multiple source executors. Use `source_ids` instead.",
            )),
        }
    }

    /// Reads a value of the shared state.
    ///
    /// # Errors
    ///
    /// The value has another type.
    pub fn get_state<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.scope.state().get(key)
    }

    /// Reads a value of the shared state, or sets it when the state has none.
    ///
    /// # Errors
    ///
    /// The value in the state has another type, or the new one has no JSON form.
    pub fn get_or_set_state<T: Serialize + DeserializeOwned>(
        &self,
        key: &str,
        first: impl FnOnce() -> T,
    ) -> Result<T> {
        if let Some(value) = self.get_state(key)? {
            return Ok(value);
        }
        let value = first();
        self.set_state(key, &value)?;
        Ok(value)
    }

    /// Sets a value of the shared state. It counts when this round ends well.
    ///
    /// # Errors
    ///
    /// The value has no JSON form.
    pub fn set_state<T: Serialize>(&self, key: impl Into<String>, value: T) -> Result<()> {
        self.scope.change_state(|state| state.set(key, value))
    }

    /// True when the shared state has the key.
    #[must_use]
    pub fn has_state(&self, key: &str) -> bool {
        self.scope.state().has(key)
    }

    /// Deletes a value of the shared state.
    ///
    /// # Errors
    ///
    /// The key has no value.
    pub fn delete_state(&self, key: &str) -> Result<()> {
        self.scope.change_state(|state| state.delete(key))
    }

    /// True when the reader of the run wants each part at once.
    #[must_use]
    pub fn is_streaming(&self) -> bool {
        self.scope.facts().streaming
    }

    /// The tools that the caller gave for this run.
    #[must_use]
    pub fn tools(&self) -> &[Tool] {
        &self.scope.facts().tools
    }

    /// The values that the caller gave for this executor: the ones for all executors, its own ones over them, and the Rust values of
    /// this run.
    ///
    /// # Errors
    ///
    /// The place of the values in the shared state has something else.
    pub fn values(&self) -> Result<Values> {
        let mut values = self.scope.facts().values.clone();
        if let Some(given) = self.run_values()? {
            let own = given.get_for(self.executor_id());
            values.all_json_mut().extend(own);
        }
        Ok(values)
    }

    /// The options of the caller for an agent that this executor runs, see [`WorkflowRun::options`](crate::WorkflowRun::options).
    #[must_use]
    pub fn agent_options(&self, agent: &dyn Agent) -> ChatOptions {
        let choose = self.scope.facts().options.as_ref();
        choose.map_or_default(|choose| choose(self.executor_id(), agent))
    }

    /// The function of the caller for the options of agents.
    pub(super) fn choose_options(&self) -> Option<ChooseOptions> {
        self.scope.facts().options.clone()
    }

    /// The Rust values of the run.
    pub(super) fn typed_values(&self) -> Values {
        self.scope.facts().values.clone()
    }

    /// The JSON values of the run for all executors.
    pub(super) fn run_values(&self) -> Result<Option<RunValues>> {
        self.get_state(RUN_VALUES)
    }

    /// Waits until the reader has all events. A handler with many events calls it after each one, so a slow reader slows it down.
    pub async fn flush(&self) {
        self.scope.flush().await;
    }

    /// The same context for other types. It is for code that is generic over its messages.
    #[must_use]
    pub fn cast<S2: DataTypes, Y2: DataTypes>(&self) -> Context<S2, Y2> {
        Context::new(Arc::clone(&self.scope))
    }
}
