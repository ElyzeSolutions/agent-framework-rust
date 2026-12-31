//! What one run of a function knows. Its steps, its driver and tasks that it started share it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Waker;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{oneshot, watch};

use super::key::{self, Calls, Inside};
use crate::checkpoint::checkpoint_error;
use crate::graph::{canonical, sha256};
use crate::run::SESSION;
use crate::{BoxError, DataValue, RequestInfo, WorkflowCheckpoint, WorkflowEvent};

const STEPS: &str = "_step_cache";
const COUNTS: &str = "_step_cache_auto_request_info_counts";
const MESSAGE: &str = "_original_message";
const ANSWERS: &str = "_answers";
const QUESTIONS: &str = "_questions";
const INSIDE: &str = "_step_cache_inside";

/// The kept result of a step.
#[derive(Clone)]
pub(super) struct Kept {
    pub(super) value: Value,
    /// How many questions without an id the step asked. The next question then gets the same number as before.
    pub(super) asked: usize,
    pub(super) inside: Inside,
}

/// Everything that a later run needs to go on.
#[derive(Clone)]
pub(super) struct Replay {
    pub(super) message: DataValue,
    pub(super) state: JsonMap,
    pub(super) steps: BTreeMap<String, Kept>,
    pub(super) answers: BTreeMap<String, DataValue>,
    /// The fingerprint of each question that was shown, by its id. An answer counts only for the question that its author saw.
    pub(super) questions: BTreeMap<String, String>,
    /// The session of an agent that got the open questions.
    pub(super) owner: Option<String>,
    pub(super) requests: BTreeMap<String, RequestInfo>,
}

impl Replay {
    pub(super) fn new(message: DataValue) -> Self {
        Self {
            message,
            state: JsonMap::new(),
            steps: BTreeMap::new(),
            answers: BTreeMap::new(),
            questions: BTreeMap::new(),
            owner: None,
            requests: BTreeMap::new(),
        }
    }

    pub(super) fn save(&self, name: &str, signature: &str) -> Result<WorkflowCheckpoint> {
        let mut checkpoint = WorkflowCheckpoint::new(name, signature);
        let steps = self.steps.iter();
        let values: JsonMap = steps
            .map(|(key, one)| (key.clone(), one.value.clone()))
            .collect();
        let steps = self.steps.iter();
        let counts: JsonMap = steps
            .map(|(key, one)| (key.clone(), one.asked.into()))
            .collect();
        let with_inside = self
            .steps
            .iter()
            .filter(|(_, one)| one.inside != Inside::default());
        let insides: BTreeMap<&String, &Inside> =
            with_inside.map(|(key, one)| (key, &one.inside)).collect();
        checkpoint.state.clone_from(&self.state);
        for (key, value) in [
            (STEPS, Value::Object(values)),
            (COUNTS, Value::Object(counts)),
            (MESSAGE, serde_json::to_value(&self.message)?),
            (ANSWERS, serde_json::to_value(&self.answers)?),
            (QUESTIONS, serde_json::to_value(&self.questions)?),
            (INSIDE, serde_json::to_value(insides)?),
        ] {
            checkpoint.state.insert(key.to_owned(), value);
        }
        checkpoint.pending_request_info_events = self.requests.clone();
        if let Some(owner) = &self.owner {
            let owner = owner.as_str().into();
            checkpoint.metadata.insert(SESSION.to_owned(), owner);
        }
        Ok(checkpoint)
    }

    pub(super) fn restore(checkpoint: WorkflowCheckpoint) -> Result<Self> {
        let mut state = checkpoint.state;
        let mut take = |key: &str| state.remove(key).unwrap_or_default();
        let (values, counts) = (take(STEPS), take(COUNTS));
        let (message, answers) = (take(MESSAGE), take(ANSWERS));
        let mut insides: BTreeMap<String, Inside> = read(take(INSIDE))?;
        let questions = read(take(QUESTIONS))?;
        let owner = checkpoint.metadata.get(SESSION);
        let Value::Object(values) = values else {
            return Err(checkpoint_error(
                "The checkpoint has no kept results of steps. It is not from a function workflow.",
            ));
        };
        let mut steps = BTreeMap::new();
        for (key, value) in values {
            key::check(&key)?;
            let asked = counts.get(&key).and_then(Value::as_u64).unwrap_or(0);
            let asked = usize::try_from(asked).unwrap_or(0);
            let inside = insides.remove(&key).unwrap_or_default();
            let kept = Kept {
                value,
                asked,
                inside,
            };
            steps.insert(key, kept);
        }
        Ok(Self {
            message: serde_json::from_value(message)?,
            answers: read(answers)?,
            questions,
            owner: owner.and_then(Value::as_str).map(str::to_owned),
            state,
            steps,
            requests: checkpoint.pending_request_info_events,
        })
    }
}

/// Reads a part of the state. An older checkpoint does not have each one.
fn read<T: DeserializeOwned + Default>(value: Value) -> Result<T> {
    if value.is_null() {
        return Ok(T::default());
    }
    Ok(serde_json::from_value(value)?)
}

/// A checkpoint that waits for the storage. The run owns it, so it is saved also when its step is dropped.
pub(super) struct Save {
    pub(super) checkpoint: WorkflowCheckpoint,
    pub(super) done: oneshot::Sender<Result<()>>,
}

/// A step that runs now.
pub(super) struct Active {
    parent: Option<u64>,
    /// The step, or a step inside of it, waits for an answer.
    asks: bool,
    asked: usize,
    inside: Inside,
}

pub(super) struct Place {
    pub(super) replay: Replay,
    pub(super) events: VecDeque<WorkflowEvent>,
    pub(super) calls: Calls,
    pub(super) saves: VecDeque<Save>,
    pub(super) waker: Option<Waker>,
    active: HashMap<u64, Active>,
    next_active: u64,
    asked: usize,
    /// A question waits for its answer. Only steps that run already go on.
    pub(super) paused: bool,
    closed: bool,
}

impl Place {
    /// True when the code at this place may still do something. `None` is the function itself.
    pub(super) fn is_open(&self, step: Option<u64>) -> bool {
        if self.closed || !self.paused {
            return !self.closed;
        }
        let step = step.and_then(|step| self.active.get(&step));
        step.is_some_and(|step| !step.asks)
    }

    pub(super) const fn is_closed(&self) -> bool {
        self.closed
    }

    /// True while a step runs that does not wait for an answer.
    pub(super) fn is_busy(&self) -> bool {
        self.active.values().any(|step| !step.asks)
    }

    pub(super) fn enter(&mut self, parent: Option<u64>) -> u64 {
        let id = self.next_active;
        self.next_active += 1;
        let step = Active {
            parent,
            asks: false,
            asked: 0,
            inside: Inside::default(),
        };
        self.active.insert(id, step);
        id
    }

    pub(super) fn leave(&mut self, step: u64) {
        self.active.remove(&step);
    }

    /// The result of a step with everything that it did inside. `None` when it waits for an answer: then its result is not the real one.
    pub(super) fn kept(&self, step: u64, value: Value) -> Option<Kept> {
        let step = self.active.get(&step).filter(|step| !step.asks)?;
        Some(Kept {
            value,
            asked: step.asked,
            inside: step.inside.clone(),
        })
    }

    /// A step started another one.
    pub(super) fn enter_key(&mut self, step: Option<u64>, key: &str) {
        self.change_line(step, |step| step.inside.steps.push(key.to_owned()));
    }

    /// Begins a question. Gives its answer when there is one.
    ///
    /// # Errors
    ///
    /// The id belongs to another question.
    pub(super) fn answer_to(
        &mut self,
        step: Option<u64>,
        id: &str,
        question: &DataValue,
    ) -> Result<Option<DataValue>> {
        self.calls.ask(id)?;
        self.change_line(step, |step| step.inside.questions.push(id.to_owned()));
        let print = question.to_json().ok();
        let print = print.map(|question| sha256(&canonical(&question)));
        if let Some(answer) = self.replay.answers.get(id) {
            let shown = self.replay.questions.get(id);
            if shown.is_some() && shown != print.as_ref() {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    format!(
                        "The question '{id}' changed after it was answered. Make the values of a question in a step, so they stay the \
                         same."
                    ),
                ));
            }
            return Ok(Some(answer.clone()));
        }
        if let Some(print) = print {
            self.replay.questions.insert(id.to_owned(), print);
        }
        Ok(None)
    }

    fn change_line(&mut self, step: Option<u64>, change: impl Fn(&mut Active)) {
        let mut next = step;
        while let Some(step) = next.and_then(|id| self.active.get_mut(&id)) {
            change(step);
            next = step.parent;
        }
    }

    /// Counts questions without an id. Returns the number of the first one.
    pub(super) fn count_asks(&mut self, step: Option<u64>, count: usize) -> usize {
        let first = self.asked;
        self.asked += count;
        self.change_line(step, |step| step.asked += count);
        first
    }

    pub(super) fn ask(&mut self, step: Option<u64>, request: RequestInfo) {
        self.paused = true;
        self.change_line(step, |step| step.asks = true);
        let id = request.request_id.clone();
        self.replay.requests.insert(id, request.clone());
        self.emit(WorkflowEvent::Request(request));
    }

    pub(super) fn emit(&mut self, event: WorkflowEvent) {
        self.events.push_back(event);
        self.wake();
    }

    pub(super) fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.wake_by_ref();
        }
    }
}

/// What the caller wants from the run.
#[derive(Clone, Copy, Default)]
pub(super) struct Wishes {
    pub(super) streaming: bool,
    pub(super) sensitive: bool,
    /// Each finished step is saved.
    pub(super) saves: bool,
}

pub(super) struct Run {
    pub(super) name: Arc<str>,
    pub(super) signature: String,
    pub(super) wishes: Wishes,
    /// Rust values of the caller for this run only.
    pub(super) values: Values,
    /// No workflow reads the events or gives answers.
    pub(super) detached: bool,
    place: Mutex<Place>,
    end: watch::Sender<bool>,
}

impl Run {
    pub(super) fn new(name: Arc<str>, signature: String, replay: Replay) -> Self {
        let calls = Calls::after(&replay.steps);
        Self {
            name,
            signature,
            wishes: Wishes::default(),
            values: Values::new(),
            detached: false,
            place: Mutex::new(Place {
                replay,
                events: VecDeque::new(),
                calls,
                saves: VecDeque::new(),
                waker: None,
                active: HashMap::new(),
                next_active: 0,
                asked: 0,
                paused: false,
                closed: false,
            }),
            end: watch::Sender::new(false),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Place> {
        self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the run for everything that still has its context.
    pub(super) fn close(&self) {
        self.lock().closed = true;
        self.end.send_replace(true);
    }

    /// Waits for the end of the run. The function is dropped while it waits. Only a task of its own sees the error.
    pub(super) async fn ended(&self) -> BoxError {
        // The sender lives in `self`, so the wait cannot fail.
        let _ = self.end.subscribe().wait_for(|ended| *ended).await;
        "The run of the workflow ended.".into()
    }
}
