//! Where all executions of one workflow put their messages, events and requests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{Agent, ChatOptions, Tool, Values};

use crate::graph::Designation;
use crate::spans::{Hidden, Spans};
use crate::{RequestInfo, State, WorkflowEvent, WorkflowMessage};

/// Lives as long as the workflow. A run empties it in rounds.
#[derive(Default)]
pub(crate) struct Board {
    place: Mutex<Place>,
    pub(crate) state: State,
}

#[derive(Default)]
struct Place {
    messages: Vec<WorkflowMessage>,
    events: VecDeque<WorkflowEvent>,
    /// Open requests in the order in which they came.
    requests: Vec<RequestInfo>,
    /// An executor ended the run.
    halted: bool,
    waiting: Vec<Waker>,
}

/// Gives the options for an agent: the id of its executor, and the agent.
pub(crate) type ChooseOptions = Arc<dyn Fn(&str, &dyn Agent) -> ChatOptions + Send + Sync>;

/// What an execution must know about the run around it.
#[derive(Clone, Default)]
pub(crate) struct RunFacts {
    pub(crate) streaming: bool,
    /// Tools of the caller for this run only. They never go into a checkpoint.
    pub(crate) tools: Vec<Tool>,
    /// Rust values of the caller for this run only.
    pub(crate) values: Values,
    /// Gives the options for each agent of this run.
    pub(crate) options: Option<ChooseOptions>,
    pub(crate) designation: Arc<Designation>,
    /// Events of failures have the texts of errors. `None` follows the telemetry.
    pub(crate) sensitive: Option<bool>,
    pub(crate) hidden: Hidden,
    /// Somebody reads the events while the executors work.
    pub(crate) live: bool,
}

impl RunFacts {
    pub(crate) fn spans(&self) -> Spans<'_> {
        Spans::new(Telemetry::of(&self.values), self.hidden)
    }

    pub(crate) fn is_sensitive(&self) -> bool {
        let own = self.sensitive;
        own.unwrap_or_else(|| Telemetry::of(&self.values).is_sensitive())
    }
}

impl Place {
    fn is_open(&self, id: &str) -> bool {
        self.requests.iter().any(|open| open.request_id == id)
    }
}

impl Board {
    fn lock(&self) -> MutexGuard<'_, Place> {
        self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn send(&self, message: WorkflowMessage) {
        self.lock().messages.push(message);
    }

    pub(crate) fn has_messages(&self) -> bool {
        !self.lock().messages.is_empty()
    }

    pub(crate) fn take_messages(&self) -> Vec<WorkflowMessage> {
        std::mem::take(&mut self.lock().messages)
    }

    pub(crate) fn messages(&self) -> Vec<WorkflowMessage> {
        self.lock().messages.clone()
    }

    pub(crate) fn emit(&self, event: WorkflowEvent) {
        let waiting = {
            let mut place = self.lock();
            place.events.push_back(event);
            std::mem::take(&mut place.waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
    }

    pub(crate) fn next_event(&self) -> Option<WorkflowEvent> {
        let (event, waiting) = {
            let mut place = self.lock();
            let event = place.events.pop_front();
            let empty = place.events.is_empty();
            let waiting = if empty {
                std::mem::take(&mut place.waiting)
            } else {
                Vec::new()
            };
            (event, waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
        event
    }

    /// Ready when an event waits.
    pub(crate) fn poll_event(&self, context: &Context<'_>) -> Poll<()> {
        self.poll(context, |place| !place.events.is_empty())
    }

    /// Ready when the reader has all events.
    pub(crate) fn poll_read(&self, context: &Context<'_>) -> Poll<()> {
        self.poll(context, |place| place.events.is_empty())
    }

    fn poll(&self, context: &Context<'_>, ready: impl Fn(&Place) -> bool) -> Poll<()> {
        let mut place = self.lock();
        if ready(&place) {
            return Poll::Ready(());
        }
        let known = |waker: &Waker| waker.will_wake(context.waker());
        if !place.waiting.iter().any(known) {
            place.waiting.push(context.waker().clone());
        }
        Poll::Pending
    }

    /// Remembers the request until its answer comes, and shows it to the reader. False when a request with this id is open: an answer
    /// to the first question must never reach the second one.
    #[must_use]
    pub(crate) fn ask(&self, request: RequestInfo) -> bool {
        {
            let mut place = self.lock();
            if place.is_open(&request.request_id) {
                return false;
            }
            place.requests.push(request.clone());
        }
        self.emit(WorkflowEvent::Request(request));
        true
    }

    /// True when a request with this id waits for its answer.
    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.lock().is_open(id)
    }

    pub(crate) fn requests(&self) -> Vec<RequestInfo> {
        self.lock().requests.clone()
    }

    /// Closes a request. It is then unknown.
    pub(crate) fn close_request(&self, id: &str) -> Option<RequestInfo> {
        let mut place = self.lock();
        let index = place
            .requests
            .iter()
            .position(|open| open.request_id == id)?;
        // An event that nobody read yet would show a request that is closed.
        place.events.retain(
            |event| !matches!(event, WorkflowEvent::Request(request) if request.request_id == id),
        );
        Some(place.requests.remove(index))
    }

    /// Opens closed requests again, without an event, each at its place in the order of `before`.
    pub(crate) fn reopen(&self, before: &[RequestInfo], closed: &[RequestInfo]) {
        let mut place = self.lock();
        let is_in = |list: &[RequestInfo], id: &str| list.iter().any(|one| one.request_id == id);
        let open = std::mem::take(&mut place.requests);
        // An executor can have asked again with the same id.
        let is_back =
            |one: &&RequestInfo| is_in(closed, &one.request_id) && !is_in(&open, &one.request_id);
        let is_old = |one: &RequestInfo| is_in(before, &one.request_id);
        let mut requests = Vec::with_capacity(open.len() + closed.len());
        for one in before {
            let now = open.iter().find(|now| now.request_id == one.request_id);
            requests.extend(now.or(Some(one).filter(is_back)).cloned());
        }
        requests.extend(open.iter().filter(|one| !is_old(one)).cloned());
        place.requests = requests;
    }

    /// Ends the run after this round.
    pub(crate) fn halt(&self, executor_id: Arc<str>) {
        self.lock().halted = true;
        self.emit(WorkflowEvent::Halted { executor_id });
    }

    /// True once when an executor ended the run.
    pub(crate) fn take_halt(&self) -> bool {
        std::mem::take(&mut self.lock().halted)
    }

    /// Forgets the messages and the requests that wait.
    pub(crate) fn drop_work(&self) {
        let mut place = self.lock();
        place.messages.clear();
        place.requests.clear();
    }

    /// Forgets everything but the state.
    pub(crate) fn reset(&self) {
        let mut place = self.lock();
        place.messages.clear();
        place.events.clear();
        place.requests.clear();
        place.halted = false;
    }

    /// Forgets what a run that somebody dropped left for its reader.
    pub(crate) fn drop_events(&self) {
        let mut place = self.lock();
        place.events.clear();
        place.halted = false;
    }
}
