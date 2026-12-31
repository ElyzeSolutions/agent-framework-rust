//! Runs an agent for the tasks of a server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use a2a::{A2AError, Message as WireMessage, StreamResponse, TaskState};
use a2a_server::{AgentExecutor, ExecutorContext};
use agent_framework_core::telemetry::log_text;
use agent_framework_core::{Agent, ChatOptions, StopToken, Values, share};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::Instrument as _;
use uuid::Uuid;

use super::builder::A2AExecutorBuilder;
use super::events::{EventWriter, TaskPlace};
use super::request::Accepted;
use super::run::{Order, failure_message, work};
use super::sessions::Sessions;

/// Runs an agent for the tasks of an A2A server.
///
/// [`A2AServer`](super::A2AServer) is the ready server around it. It also fits into each other server of the A2A project, as an
/// [`AgentExecutor`].
///
/// Each run gets the new message, and a session of the conversation. The task goes from submitted to working. Each message of the
/// agent becomes an artifact, and then the task is completed, failed or canceled. When the answer has a continuation token, the task
/// goes on working.
///
/// A clone is the same executor.
#[derive(Clone)]
pub struct A2AExecutor(pub(super) Arc<Inner>);

pub(super) struct Inner {
    pub settings: Settings,
    /// The runs of now. A task can have two, when a caller sends the next message early.
    running: Mutex<HashMap<Uuid, Run>>,
}

struct Run {
    task_id: String,
    /// Who started it, when the server knows its callers. An id of a task alone is no proof.
    caller: Option<String>,
    stop: StopToken,
}

pub(super) struct Settings {
    pub agent: Arc<dyn Agent>,
    pub stream: Option<bool>,
    pub options: ChatOptions,
    pub values: Values,
    pub accepted: Accepted,
    pub sessions: Sessions,
    pub writer: Arc<dyn Fn() -> Box<dyn EventWriter> + Send + Sync>,
    pub tells_errors: bool,
}

impl A2AExecutor {
    /// Starts the settings of an executor for this agent.
    pub fn builder(agent: impl Agent + 'static) -> A2AExecutorBuilder {
        A2AExecutorBuilder::new(share(agent, |it| it))
    }

    pub(super) fn new(settings: Settings) -> Self {
        Self(Arc::new(Inner {
            settings,
            running: Mutex::default(),
        }))
    }

    fn running(&self) -> MutexGuard<'_, HashMap<Uuid, Run>> {
        self.0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the work for a task. The events end with the end of the task.
    pub(super) fn start(
        &self,
        context: ExecutorContext,
        caller: Option<String>,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        let owner = caller.clone();
        let order = match Order::read(context, caller) {
            Ok(order) => order,
            Err(error) => return stream::iter([Err(error)]).boxed(),
        };
        let place = order.place.clone();
        let stop = StopToken::new();
        let turn = Turn {
            executor: self.clone(),
            id: Uuid::new_v4(),
        };
        let run = Run {
            task_id: place.task_id.clone(),
            caller: owner,
            stop: stop.clone(),
        };
        self.running().insert(turn.id, run);
        let (out, events) = mpsc::channel(16);
        let executor = self.clone();
        let of_run = stop.clone();
        // The work has a task of its own: when nobody reads the events any more, it still saves the session.
        let work = async move {
            work(&executor.0.settings, order, of_run, &out).await;
            drop(turn);
        };
        let state = Running {
            events,
            work: Some(tokio::spawn(work.in_current_span())),
            place,
            _stop: StopAtDrop(stop),
        };
        stream::unfold(state, |mut state| async move {
            let event = state.next().await?;
            Some((Ok(event), state))
        })
        .boxed()
    }

    /// Stops the runs of a task that this caller started.
    pub(super) fn cancel_for(
        &self,
        context: ExecutorContext,
        caller: Option<&str>,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        self.stop(&context.task_id, caller);
        let place = place_of(context.task_id, context.context_id);
        let no_message: Option<WireMessage> = None;
        let event = place.map(|place| place.status(TaskState::Canceled, no_message));
        stream::iter([event]).boxed()
    }

    fn stop(&self, task_id: &str, caller: Option<&str>) {
        let running = self.running();
        let is_meant = |run: &&Run| run.task_id == task_id && run.caller.as_deref() == caller;
        let of_task = running.values().filter(is_meant);
        let stops: Vec<_> = of_task.map(|run| run.stop.clone()).collect();
        // A stop can wake code that needs the list.
        drop(running);
        for stop in stops {
            stop.stop("the caller canceled the task");
        }
    }
}

/// Takes a run out of the list, also after a panic.
struct Turn {
    executor: A2AExecutor,
    id: Uuid,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.executor.running().remove(&self.id);
    }
}

/// Stops a run that nobody reads.
#[must_use = "the run stops when this value is dropped"]
pub(super) struct StopAtDrop(pub StopToken);

impl Drop for StopAtDrop {
    fn drop(&mut self) {
        self.0.stop("nobody reads the answer");
    }
}

struct Running {
    events: mpsc::Receiver<StreamResponse>,
    work: Option<JoinHandle<()>>,
    place: TaskPlace,
    _stop: StopAtDrop,
}

impl Running {
    async fn next(&mut self) -> Option<StreamResponse> {
        if let Some(event) = self.events.recv().await {
            return Some(event);
        }
        // The agent panicked. Without an end the caller would wait for ever.
        let error = self.work.take()?.await.err()?;
        tracing::error!(error = %log_text(&error), "the agent stopped in the middle of its work");
        let message = failure_message(&self.place, None);
        Some(self.place.status(TaskState::Failed, Some(message)))
    }
}

#[async_trait::async_trait]
impl AgentExecutor for A2AExecutor {
    fn execute(
        &self,
        context: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        self.start(context, None)
    }

    fn cancel(
        &self,
        context: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        self.cancel_for(context, None)
    }
}

/// The place of a task. The SDK always gives the id of a conversation, but not each server does.
pub(super) fn place_of(task_id: String, context_id: String) -> Result<TaskPlace, A2AError> {
    if context_id.is_empty() {
        let text = "Context ID must be provided in the RequestContext";
        return Err(A2AError::invalid_params(text));
    }
    Ok(TaskPlace {
        task_id,
        context_id,
    })
}
