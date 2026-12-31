//! What a function workflow and its steps can do.

use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::oneshot;
use tracing::warn;

use super::Step;
use super::place::{Kept, Place, Replay, Run, Save};
use crate::executor::to_error;
use crate::run::fit_answer;
use crate::{
    BoxError, DataType, DataValue, ErrorDetails, RequestInfo, WorkflowData, WorkflowEvent,
};

tokio::task_local! {
    /// The innermost step or function that runs now.
    static CURRENT: RunContext;
}

/// The door of a [`FunctionWorkflow`](crate::FunctionWorkflow) and of its steps to the run.
#[derive(Clone)]
pub struct RunContext {
    run: Arc<Run>,
    step: Option<u64>,
}

impl RunContext {
    pub(super) const fn new(run: Arc<Run>) -> Self {
        Self { run, step: None }
    }

    /// A context without a workflow, for a test of a step. It keeps state, and it cannot ask the outside.
    #[must_use]
    pub fn detached() -> Self {
        let replay = Replay::new(DataValue::json(Value::Null));
        let mut run = Run::new("detached".into(), String::new(), replay);
        run.detached = true;
        Self::new(Arc::new(run))
    }

    /// The Rust values that the caller gave with [`WorkflowRun::value`](crate::WorkflowRun::value). Give them to an agent that the
    /// function runs, so its spans follow the same switches.
    #[must_use]
    pub fn values(&self) -> &Values {
        &self.run.values
    }

    /// The context of the workflow function or step that runs now. A task of its own has none.
    #[must_use]
    pub fn current() -> Option<Self> {
        CURRENT.try_with(Clone::clone).ok()
    }

    /// Runs a future in which [`RunContext::current`] is this context.
    pub(super) async fn scope<F: Future>(self, work: F) -> F::Output {
        CURRENT.scope(self, work).await
    }

    /// The place from which the call really comes. A step can use the context of the function around it.
    fn step_now(&self) -> Option<u64> {
        let current = Self::current().filter(|current| Arc::ptr_eq(&current.run, &self.run));
        current.map_or(self.step, |current| current.step)
    }

    /// Runs a step, or gives its kept result.
    ///
    /// After a question to the outside no new step starts. Steps that run already finish, and their results are kept.
    ///
    /// # Errors
    ///
    /// The step fails, or its kept result does not fit.
    pub fn step<I, T>(
        &self,
        step: &Step<I, T>,
        input: I,
    ) -> impl Future<Output = Result<T, BoxError>> + Send + use<I, T>
    where
        I: Serialize + Send + 'static,
        T: Serialize + DeserializeOwned + Send + 'static,
    {
        self.clone().run_step(step.clone(), input)
    }

    async fn run_step<I, T>(self, step: Step<I, T>, input: I) -> Result<T, BoxError>
    where
        I: Serialize,
        T: Serialize + DeserializeOwned,
    {
        let caller = self.step_now();
        if !self.run.lock().is_open(caller) {
            return Err(self.run.ended().await);
        }
        let name = step.shared_name();
        let data = serde_json::to_value(&input)?;
        let identity = step.identity(&input);
        let key = {
            let mut place = self.run.lock();
            let key = place.calls.next(&identity, &data)?;
            place.enter_key(caller, &key);
            if let Some(kept) = place.replay.steps.get(&key).cloned() {
                place.count_asks(caller, kept.asked);
                place.emit(WorkflowEvent::ExecutorBypassed {
                    executor_id: name,
                    data: DataValue::json(kept.value.clone()),
                });
                drop(place);
                return Ok(serde_json::from_value(kept.value)?);
            }
            place.calls.check_version(&key)?;
            place.emit(WorkflowEvent::ExecutorInvoked {
                executor_id: Arc::clone(&name),
                data: DataValue::json(data),
            });
            key
        };
        let active = Running::enter(&self.run, caller);
        let own = Self {
            run: Arc::clone(&self.run),
            step: Some(active.id),
        };
        let work = step.work(input, own.clone());
        let result = match own.scope(work).await {
            Ok(result) => result,
            Err(error) => {
                let error = to_error(error);
                let details = ErrorDetails::new(&error, self.run.wishes.sensitive).of(&name);
                self.run.lock().emit(WorkflowEvent::ExecutorFailed {
                    executor_id: name,
                    details,
                });
                return Err(error.into());
            }
        };
        let value = serde_json::to_value(&result)?;
        let kept = {
            let mut place = self.run.lock();
            match place.kept(active.id, value.clone()) {
                Some(kept) => Some(self.keep(&mut place, key, kept)?),
                None => None,
            }
        };
        let Some(saved) = kept else {
            // The step gave up its question. Its result is not the real one.
            return Err(self.run.ended().await);
        };
        self.run.lock().emit(WorkflowEvent::ExecutorCompleted {
            executor_id: name,
            data: vec![DataValue::json(value)],
        });
        if let Some(saved) = saved {
            // Without an answer the run is over, and nobody waits for this step.
            saved.await.unwrap_or(Ok(()))?;
        }
        drop(active);
        Ok(result)
    }

    /// Keeps the result, and gives a checkpoint with it to the driver of the run.
    fn keep(
        &self,
        place: &mut Place,
        key: String,
        kept: Kept,
    ) -> Result<Option<oneshot::Receiver<Result<()>>>> {
        place.replay.steps.insert(key, kept);
        if !self.run.wishes.saves || place.is_closed() {
            return Ok(None);
        }
        let checkpoint = place.replay.save(&self.run.name, &self.run.signature)?;
        let (done, saved) = oneshot::channel();
        place.saves.push_back(Save { checkpoint, done });
        place.wake();
        Ok(Some(saved))
    }

    /// Asks the outside, for example a person, and gives the answer.
    ///
    /// Without an answer the run ends here. A later run with the answer starts the function again and gets the answer at this place.
    /// The id of the question is `auto::<number>`, in the order of the questions. Give an own id with [`RunContext::ask_with_id`]
    /// when parts of the function run at the same time.
    ///
    /// # Errors
    ///
    /// The answer has another type.
    pub fn ask<Q: WorkflowData, A: WorkflowData>(
        &self,
        question: Q,
    ) -> impl Future<Output = Result<A, BoxError>> + Send + use<Q, A> {
        self.clone().ask_for(None, question.into_value())
    }

    /// Asks the outside with an id of your own. The id must be the same in each run, and each question needs an id of its own.
    ///
    /// The question must be the same in each run, too. So read a clock, a price or a random value in a [`Step`].
    ///
    /// # Errors
    ///
    /// - The answer has another type.
    /// - Another question has the id, or the question is not the one that was answered.
    pub fn ask_with_id<Q: WorkflowData, A: WorkflowData>(
        &self,
        id: &str,
        question: Q,
    ) -> impl Future<Output = Result<A, BoxError>> + Send + use<Q, A> {
        self.clone()
            .ask_for(Some(id.to_owned()), question.into_value())
    }

    async fn ask_for<A: WorkflowData>(
        self,
        id: Option<String>,
        question: DataValue,
    ) -> Result<A, BoxError> {
        if self.run.detached {
            return Err("A step without a workflow cannot ask the outside.".into());
        }
        let step = self.step_now();
        {
            let mut place = self.run.lock();
            if !place.is_closed() {
                let id = id.unwrap_or_else(|| format!("auto::{}", place.count_asks(step, 1)));
                let wanted = A::data_type();
                if let Some(answer) = place.answer_to(step, &id, &question)? {
                    let answer = fit_answer(&answer, &wanted);
                    return answer
                        .get()
                        .ok_or_else(|| mismatch(&id, &wanted, &answer).into());
                }
                place.ask(
                    step,
                    RequestInfo {
                        request_id: id,
                        source_executor_id: self.run.name.to_string(),
                        data: question,
                        response_type: wanted,
                    },
                );
            }
        }
        Err(self.run.ended().await)
    }

    /// Reads a value of the state of the workflow.
    ///
    /// # Errors
    ///
    /// The value has another type.
    pub fn get_state<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let value = self.run.lock().replay.state.get(key).cloned();
        Ok(value.map(serde_json::from_value).transpose()?)
    }

    /// Sets a value of the state of the workflow. Checkpoints keep it. After a question to the outside it changes nothing.
    ///
    /// # Errors
    ///
    /// The key starts with `_`, or the value has no JSON form.
    pub fn set_state<T: Serialize>(&self, key: impl Into<String>, value: T) -> Result<()> {
        let key = key.into();
        if key.starts_with('_') {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "State key '{key}' starts with '_', which is reserved for framework bookkeeping."
                ),
            ));
        }
        let value = serde_json::to_value(value)?;
        self.write(|place| {
            place.replay.state.insert(key, value);
        });
        Ok(())
    }

    /// Shows an own event to the reader of the run.
    pub fn emit(&self, name: impl Into<String>, data: impl WorkflowData) {
        let (name, data) = (name.into(), data.into_value());
        let executor_id = Arc::clone(&self.run.name);
        self.write(|place| {
            place.emit(WorkflowEvent::Custom {
                name,
                executor_id,
                data,
            });
        });
    }

    /// Shows an output of the middle of the workflow to the reader of the run.
    pub fn progress(&self, data: impl WorkflowData) {
        let data = data.into_value();
        let executor_id = Arc::clone(&self.run.name);
        self.write(|place| place.emit(WorkflowEvent::Intermediate { executor_id, data }));
    }

    fn write(&self, write: impl FnOnce(&mut Place)) {
        let step = self.step_now();
        let mut place = self.run.lock();
        if place.is_open(step) {
            write(&mut place);
        } else {
            warn!(
                "The workflow '{}' waits for an answer or ended. A later change of its state and a later event have no effect.",
                self.run.name
            );
        }
    }

    /// True when the reader of the run wants each part at once.
    #[must_use]
    pub fn is_streaming(&self) -> bool {
        self.run.wishes.streaming
    }
}

pub(super) fn mismatch(id: &str, wanted: &DataType, answer: &DataValue) -> Error {
    let found = answer.data_type();
    let text =
        format!("Response type mismatch for request ID {id}: expected {wanted}, got {found}");
    Error::new(ErrorKind::InvalidValue, text)
}

/// Says that a step runs, also until it is dropped in the middle.
struct Running {
    run: Arc<Run>,
    id: u64,
}

impl Running {
    fn enter(run: &Arc<Run>, parent: Option<u64>) -> Self {
        let id = run.lock().enter(parent);
        let run = Arc::clone(run);
        Self { run, id }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut place = self.run.lock();
        place.leave(self.id);
        // The driver may wait for this step before it ends the run.
        place.wake();
    }
}

impl std::fmt::Debug for RunContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunContext")
            .field("workflow", &self.run.name)
            .finish_non_exhaustive()
    }
}
