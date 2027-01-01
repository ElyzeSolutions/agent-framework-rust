//! Runs the code of a workflow again over the history of its instance.
//!
//! The SDK of the scheduler cannot wait for the first of several steps of different kinds. So this module reads the history itself. It
//! numbers each step that the code starts. A step that is in the history gives its old result, and a new one becomes an action. The
//! code runs from its start in each turn, and the turn ends when the code waits for something that is not in the history yet.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::SystemTime;

use agent_framework_core::types::{Error, ErrorKind, Result};
use anyhow::{Context as _, bail, ensure};
use chrono::{DateTime, Utc};
use durabletask::EntityId;
use durabletask::wire::history_event::EventType as Event;
use durabletask::wire::orchestrator_action::OrchestratorActionType as Action;
use durabletask::wire::send_entity_message_action::EntityMessageType;
use durabletask::wire::{
    CompleteOrchestrationAction, CreateSubOrchestrationAction, EntityOperationCalledEvent,
    ExecutionStartedEvent, OrchestrationStatus, OrchestratorAction, OrchestratorRequest,
    OrchestratorResponse, ScheduleTaskAction, SendEntityMessageAction, TaskFailureDetails,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::names::answer_event_name;

/// The result of a step: JSON text, or why it failed.
pub(super) type StepResult = Result<Option<String>, StepFailure>;

/// Why a step failed. The text can have private data of the program.
#[derive(Clone)]
pub(super) struct StepFailure {
    pub(super) kind: String,
    pub(super) message: String,
}

impl fmt::Debug for StepFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StepFailure")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl StepFailure {
    fn of(details: Option<TaskFailureDetails>) -> Self {
        let details = details.unwrap_or_default();
        Self {
            kind: details.error_type,
            message: details.error_message,
        }
    }
}

/// Something that the code waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// An activity or a child, by the number of its action.
    Action(i32),
    /// An operation of an entity, by the id of the call.
    Call(String),
    /// The event with this name that has this number among all events of the name.
    Event(String, usize),
}

/// How an instance began.
#[derive(Clone)]
pub(super) struct Start {
    pub(super) instance: String,
    pub(super) parent: Option<String>,
    pub(super) input: Option<String>,
}

struct Done {
    place: usize,
    result: StepResult,
}

/// The past of an instance, sorted by step.
#[derive(Default)]
struct Past {
    start: Option<ExecutionStartedEvent>,
    actions: HashMap<i32, Done>,
    calls: HashMap<String, Done>,
    events: HashMap<String, Vec<Done>>,
    /// The time of each place.
    times: Vec<DateTime<Utc>>,
    /// The actions that the scheduler has already, in their order.
    known: Vec<(i32, Known)>,
    is_suspended: bool,
    /// The reason, when somebody ended the run.
    terminated: Option<Terminated>,
}

/// The order to end the run, with its reason.
struct Terminated(Option<String>);

/// An action in the history, as far as it must be the same again.
#[derive(Debug, PartialEq, Eq)]
enum Known {
    Activity(String),
    Child(String),
    Call(String),
    Other,
}

impl Known {
    fn of_action(action: &Action) -> Self {
        match action {
            Action::ScheduleTask(one) => Self::Activity(one.name.to_lowercase()),
            Action::CreateSubOrchestration(one) => Self::Child(one.instance_id.clone()),
            Action::SendEntityMessage(SendEntityMessageAction {
                entity_message_type: Some(EntityMessageType::EntityOperationCalled(call)),
            }) => Self::Call(call.request_id.clone()),
            _ => Self::Other,
        }
    }
}

impl Past {
    fn read(request: &mut OrchestratorRequest) -> Self {
        let mut past = Self::default();
        let events = std::mem::take(&mut request.past_events)
            .into_iter()
            .chain(std::mem::take(&mut request.new_events));
        for (place, event) in events.enumerate() {
            let last = past.times.last().copied().unwrap_or_default();
            let time = event.timestamp.map(SystemTime::try_from);
            let time = time.and_then(Result::ok).map_or(last, Into::into);
            // A clock can go back, and the time of the code must not.
            past.times.push(time.max(last));
            if let Some(kind) = event.event_type {
                past.add(place, event.event_id, kind);
            }
        }
        past
    }

    fn add(&mut self, place: usize, id: i32, event: Event) {
        let done = |result| Done { place, result };
        match event {
            Event::ExecutionStarted(start) => self.start = Some(start),
            Event::TaskScheduled(one) => {
                let known = Known::Activity(one.name.to_lowercase());
                self.known.push((id, known));
            }
            Event::SubOrchestrationInstanceCreated(one) => {
                self.known.push((id, Known::Child(one.instance_id)));
            }
            Event::EntityOperationCalled(one) => {
                self.known.push((id, Known::Call(one.request_id)));
            }
            Event::TimerCreated(_) | Event::EventSent(_) | Event::EntityOperationSignaled(_) => {
                self.known.push((id, Known::Other));
            }
            // The first result counts. The scheduler can give one twice.
            Event::TaskCompleted(one) => {
                let known = self.actions.entry(one.task_scheduled_id);
                known.or_insert_with(|| done(Ok(one.result)));
            }
            Event::TaskFailed(one) => {
                let known = self.actions.entry(one.task_scheduled_id);
                known.or_insert_with(|| done(Err(StepFailure::of(one.failure_details))));
            }
            Event::SubOrchestrationInstanceCompleted(one) => {
                let known = self.actions.entry(one.task_scheduled_id);
                known.or_insert_with(|| done(Ok(one.result)));
            }
            Event::SubOrchestrationInstanceFailed(one) => {
                let known = self.actions.entry(one.task_scheduled_id);
                known.or_insert_with(|| done(Err(StepFailure::of(one.failure_details))));
            }
            Event::EntityOperationCompleted(one) => {
                let known = self.calls.entry(one.request_id);
                known.or_insert_with(|| done(Ok(one.output)));
            }
            Event::EntityOperationFailed(one) => {
                let known = self.calls.entry(one.request_id);
                known.or_insert_with(|| done(Err(StepFailure::of(one.failure_details))));
            }
            Event::EventRaised(one) => {
                // Another program can write the name in another way. The SDK of Python compares it without case, too.
                let same_name = self.events.entry(event_key(&one.name)).or_default();
                same_name.push(done(Ok(one.input)));
            }
            Event::ExecutionSuspended(_) => self.is_suspended = true,
            Event::ExecutionResumed(_) => self.is_suspended = false,
            Event::ExecutionTerminated(end) => self.terminated = Some(Terminated(end.input)),
            _ => {}
        }
    }

    fn find(&self, step: &Step) -> Option<&Done> {
        match step {
            Step::Action(number) => self.actions.get(number),
            Step::Call(id) => self.calls.get(id),
            Step::Event(name, number) => self.events.get(name)?.get(*number),
        }
    }
}

/// Events with the same key are the same. A program that writes the id of a request as the name is understood, too.
fn event_key(request: &str) -> String {
    answer_event_name(request).to_lowercase()
}

struct Inner {
    start: Start,
    execution: Option<String>,
    past: Past,
    /// The place in the history up to which the code knows it.
    cursor: usize,
    next: i32,
    actions: BTreeMap<i32, Action>,
    /// How many events of each name the code waits for or has taken.
    waits: HashMap<String, usize>,
    ids: u64,
    status: Option<Status>,
}

/// Makes what a client sees. It runs once at the end of a turn.
type Status = Box<dyn Fn() -> Value>;

/// What the code of a workflow can do. A clone is the same turn.
#[derive(Clone)]
pub(super) struct Replay(Rc<RefCell<Inner>>);

impl Replay {
    /// The id of the instance.
    pub(super) fn instance(&self) -> String {
        self.0.borrow().start.instance.clone()
    }

    /// The time of the last thing that the code waited for. It is the same in each replay.
    pub(super) fn now(&self) -> DateTime<Utc> {
        let inner = self.0.borrow();
        let times = &inner.past.times;
        times.get(inner.cursor).copied().unwrap_or_default()
    }

    /// A new id that is the same in each replay.
    pub(super) fn new_id(&self) -> String {
        let mut inner = self.0.borrow_mut();
        inner.ids += 1;
        let mut hash = Sha256::new();
        let execution = inner.execution.clone().unwrap_or_default();
        for part in [
            "agent-framework/workflow-id/v1",
            &inner.start.instance,
            &execution,
            &inner.ids.to_string(),
        ] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        let mut bytes = [0_u8; 16];
        for (to, from) in bytes.iter_mut().zip(hash.finalize()) {
            *to = from;
        }
        Uuid::from_bytes(bytes).to_string()
    }

    fn act(&self, action: Action) -> i32 {
        let mut inner = self.0.borrow_mut();
        let number = inner.next;
        inner.next = number.saturating_add(1);
        inner.actions.insert(number, action);
        number
    }

    /// Starts an activity.
    pub(super) fn activity(&self, name: &str, version: &str, input: &Value) -> Step {
        Step::Action(self.act(Action::ScheduleTask(ScheduleTaskAction {
            name: name.to_owned(),
            version: written(version),
            input: Some(input.to_string()),
            ..ScheduleTaskAction::default()
        })))
    }

    /// Starts a child orchestration.
    pub(super) fn child(&self, name: &str, version: &str, instance: &str, input: &Value) -> Step {
        let action = CreateSubOrchestrationAction {
            instance_id: instance.to_owned(),
            name: name.to_owned(),
            version: written(version),
            input: Some(input.to_string()),
            ..CreateSubOrchestrationAction::default()
        };
        Step::Action(self.act(Action::CreateSubOrchestration(action)))
    }

    /// Calls an operation of an entity.
    pub(super) fn call(&self, entity: &EntityId, operation: &str, input: &Value) -> Step {
        let id = self.new_id();
        let (instance, execution) = {
            let inner = self.0.borrow();
            (inner.start.instance.clone(), inner.execution.clone())
        };
        let call = EntityOperationCalledEvent {
            request_id: id.clone(),
            operation: operation.to_owned(),
            input: Some(input.to_string()),
            parent_instance_id: Some(instance),
            parent_execution_id: execution,
            target_instance_id: Some(entity.to_string()),
            ..EntityOperationCalledEvent::default()
        };
        self.act(Action::SendEntityMessage(SendEntityMessageAction {
            entity_message_type: Some(EntityMessageType::EntityOperationCalled(call)),
        }));
        Step::Call(id)
    }

    /// Waits for the next answer to this request that no other wait has taken. It can be there already.
    pub(super) fn event(&self, name: &str) -> Step {
        let mut inner = self.0.borrow_mut();
        let name = event_key(name);
        let count = inner.waits.entry(name.clone()).or_default();
        let number = *count;
        *count += 1;
        Step::Event(name, number)
    }

    /// Waits until one of the steps is done, and gives its place in the list. When several are done, the first one in the history
    /// counts.
    pub(super) async fn first(&self, steps: &[Step]) -> usize {
        std::future::poll_fn(|_| {
            let mut inner = self.0.borrow_mut();
            let done = steps.iter().enumerate();
            let done = done.filter_map(|(index, step)| Some((inner.past.find(step)?.place, index)));
            match done.min() {
                Some((place, index)) => {
                    inner.cursor = inner.cursor.max(place);
                    Poll::Ready(index)
                }
                None => Poll::Pending,
            }
        })
        .await
    }

    /// True when the step was done before the last thing that the code waited for. A later end is not visible yet, because an earlier
    /// turn did not see it either.
    pub(super) fn is_done(&self, step: &Step) -> bool {
        let inner = self.0.borrow();
        let done = inner.past.find(step);
        done.is_some_and(|done| done.place <= inner.cursor)
    }

    /// The result of a step that is done.
    pub(super) fn result(&self, step: &Step) -> StepResult {
        let inner = self.0.borrow();
        match inner.past.find(step) {
            Some(done) => done.result.clone(),
            None => Err(StepFailure {
                kind: "NotDone".to_owned(),
                message: "The step is not done.".to_owned(),
            }),
        }
    }

    /// Sets what a client sees.
    pub(super) fn show(&self, status: impl Fn() -> Value + 'static) {
        self.0.borrow_mut().status = Some(Box::new(status));
    }
}

fn written(version: &str) -> Option<String> {
    (!version.is_empty()).then(|| version.to_owned())
}

/// Runs one turn. The result of the code is JSON text.
///
/// An error says that the history does not fit the code, or that the request is not complete. The item then goes back to the scheduler:
/// a worker with the right code can still finish the run.
pub(super) fn turn<R>(
    mut request: OrchestratorRequest,
    code: impl FnOnce(Replay, Start) -> R,
) -> anyhow::Result<OrchestratorResponse>
where
    R: Future<Output = Result<String>>,
{
    ensure!(
        !request.requires_history_streaming,
        "the history did not come with the item"
    );
    let mut past = Past::read(&mut request);
    let started = past.start.take().context("an instance without a start")?;
    let parent = started
        .parent_instance
        .and_then(|one| one.orchestration_instance);
    let start = Start {
        instance: request.instance_id.clone(),
        parent: parent.map(|one| one.instance_id),
        input: started.input,
    };
    let (known, terminated) = (std::mem::take(&mut past.known), past.terminated.take());
    let is_suspended = past.is_suspended;
    let replay = Replay(Rc::new(RefCell::new(Inner {
        start: start.clone(),
        execution: request.execution_id.clone(),
        past,
        cursor: 0,
        next: 1,
        actions: BTreeMap::new(),
        waits: HashMap::new(),
        ids: 0,
        status: None,
    })));
    let end = {
        let mut code = pin!(code(replay.clone(), start));
        // Nothing outside of the history can wake the code.
        code.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    };
    let (mut actions, next, status) = {
        let mut inner = replay.0.borrow_mut();
        let actions = std::mem::take(&mut inner.actions);
        (actions, inner.next, inner.status.take())
    };
    for (number, known) in known {
        let same = actions.remove(&number);
        if same.is_none_or(|action| Known::of_action(&action) != known) {
            bail!("the history of the run does not fit the code of the workflow: step {number}");
        }
    }
    let mut actions: Vec<_> = actions.into_iter().collect();
    if let Some(Terminated(reason)) = terminated {
        // Nobody would read the results of new steps. A paused run ends too: nothing else would end it.
        actions = vec![(next, terminate(reason))];
    } else if is_suspended {
        // The first turn after the pause makes these actions again.
        actions.clear();
    } else if let Poll::Ready(end) = end {
        actions = vec![(next, complete(end))];
    }
    let actions = actions.into_iter().map(|(id, action)| OrchestratorAction {
        id,
        orchestrator_action_type: Some(action),
    });
    Ok(OrchestratorResponse {
        instance_id: request.instance_id,
        actions: actions.collect(),
        custom_status: status.map(|status| status().to_string()),
        ..OrchestratorResponse::default()
    })
}

fn terminate(result: Option<String>) -> Action {
    Action::CompleteOrchestration(CompleteOrchestrationAction {
        orchestration_status: OrchestrationStatus::Terminated.into(),
        result,
        ..CompleteOrchestrationAction::default()
    })
}

fn complete(end: Result<String>) -> Action {
    let end = match end {
        Ok(result) => CompleteOrchestrationAction {
            orchestration_status: OrchestrationStatus::Completed.into(),
            result: Some(result),
            ..CompleteOrchestrationAction::default()
        },
        Err(error) => CompleteOrchestrationAction {
            orchestration_status: OrchestrationStatus::Failed.into(),
            failure_details: Some(TaskFailureDetails {
                error_type: format!("{:?}", error.kind()),
                error_message: error.to_string(),
                ..TaskFailureDetails::default()
            }),
            ..CompleteOrchestrationAction::default()
        },
    };
    Action::CompleteOrchestration(end)
}

/// Runs a future that has no reason to wait, for example the condition of an edge.
///
/// The code of a workflow runs again in each turn, so a condition must not wait for something outside.
pub(super) fn at_once<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => Err(Error::new(
            ErrorKind::Unsupported,
            "A condition or a selection on an edge of a durable workflow must not wait. Do the work in an executor before the edge.",
        )),
    }
}
