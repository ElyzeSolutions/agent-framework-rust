//! One execution of one executor.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, Result};
use tracing::{Span, warn};

use super::Executor;
use crate::board::{Board, RunFacts};
use crate::graph::Yielded;
use crate::{DataType, DataValue, RequestInfo, State, WorkflowEvent, WorkflowMessage};

/// Everything that a context reaches. After the execution it is closed: later writes change nothing.
pub(super) struct Scope {
    executor: Executor,
    id: Arc<str>,
    sources: Vec<String>,
    request_id: Option<String>,
    board: Arc<Board>,
    facts: Arc<RunFacts>,
    done: Mutex<Option<Done>>,
}

/// What the execution did.
pub(super) struct Done {
    sent: Vec<DataValue>,
    yielded: Vec<DataValue>,
    /// The span of the execution. A task that keeps the context for longer does not keep the span.
    span: Span,
    /// A mistake that a method without a result found. The execution fails with it.
    mistake: Option<Error>,
}

impl Done {
    /// The result of the handler, or the first mistake that it did not see.
    pub(super) fn result(&mut self, handler: Result<()>) -> Result<()> {
        handler.and_then(|()| self.mistake.take().map_or(Ok(()), Err))
    }

    pub(super) fn all(mut self) -> Vec<DataValue> {
        self.sent.append(&mut self.yielded);
        self.sent
    }
}

impl Scope {
    pub(super) fn new(
        executor: &Executor,
        sources: Vec<String>,
        request_id: Option<String>,
        board: &Arc<Board>,
        facts: &Arc<RunFacts>,
        span: Span,
    ) -> Arc<Self> {
        Arc::new(Self {
            executor: executor.clone(),
            id: executor.shared_id(),
            sources,
            request_id,
            board: Arc::clone(board),
            facts: Arc::clone(facts),
            done: Mutex::new(Some(Done {
                sent: Vec::new(),
                yielded: Vec::new(),
                span,
                mistake: None,
            })),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Done>> {
        self.done.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `write` only while the execution is open. The lock is held, so the end of the execution waits for it.
    fn write<O>(&self, write: impl FnOnce(&mut Done) -> O) -> Option<O> {
        let mut done = self.lock();
        if done.is_none() {
            warn!(executor_id = %self.id, "A context was used after its handler ended. Nothing changed.");
        }
        done.as_mut().map(write)
    }

    /// Ends the execution. Returns what it did, once.
    pub(super) fn close(&self) -> Option<Done> {
        self.lock().take()
    }

    pub(super) fn executor_id(&self) -> &str {
        &self.id
    }

    pub(super) fn shared_id(&self) -> Arc<str> {
        Arc::clone(&self.id)
    }

    pub(super) fn source_ids(&self) -> &[String] {
        &self.sources
    }

    pub(super) fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    pub(super) fn state(&self) -> &State {
        &self.board.state
    }

    pub(super) fn facts(&self) -> &RunFacts {
        &self.facts
    }

    pub(super) fn change_state(&self, change: impl FnOnce(&State) -> Result<()>) -> Result<()> {
        self.write(|_| change(&self.board.state)).unwrap_or(Ok(()))
    }

    pub(super) fn send(&self, data: DataValue, target: Option<String>) {
        self.write(|done| {
            // A task of the handler has no span of its own.
            let current = Span::current();
            let parent = if current.is_none() {
                &done.span
            } else {
                &current
            };
            let spans = self.facts.spans();
            let place = parent.in_scope(|| spans.send(&data, target.as_deref()));
            done.sent.push(data.clone());
            let mut message = WorkflowMessage::new(data, &*self.id);
            message.target_id = target;
            message.trace_contexts = place;
            self.board.send(message);
        });
    }

    pub(super) fn output(&self, data: DataValue) {
        self.write(|done| {
            done.yielded.push(data.clone());
            let executor_id = self.shared_id();
            match self.facts.designation.classify(&self.id) {
                Some(Yielded::Output) => {
                    self.board.emit(WorkflowEvent::Output { executor_id, data });
                }
                Some(Yielded::Intermediate) => {
                    self.board
                        .emit(WorkflowEvent::Intermediate { executor_id, data });
                }
                None => {}
            }
        });
    }

    pub(super) fn emit(&self, event: WorkflowEvent) {
        self.write(|_| self.board.emit(event));
    }

    pub(super) fn halt(&self) {
        self.write(|_| self.board.halt(self.shared_id()));
    }

    pub(super) fn ask(&self, id: &str, question: DataValue, answer: DataType) {
        if !self.executor.can_answer(question.data_type(), &answer) {
            // Safe in a log: `answer` is the name of a type.
            warn!(
                executor_id = %self.id,
                "Executor '{}' requested info of type {} with expected response type {answer}, but no matching response handler \
                 is defined. Answers will not be processed.",
                self.id,
                question.data_type(),
            );
        }
        self.write(|done| {
            let is_new = self.board.ask(RequestInfo {
                request_id: id.to_owned(),
                source_executor_id: self.id.to_string(),
                data: question,
                response_type: answer,
            });
            if !is_new {
                done.mistake.get_or_insert_with(|| already_open(id));
            }
        });
    }

    pub(super) fn is_open(&self, request_id: &str) -> bool {
        self.board.is_open(request_id)
    }

    pub(super) async fn flush(&self) {
        if self.facts.live {
            std::future::poll_fn(|context| self.board.poll_read(context)).await;
        }
    }
}

fn already_open(id: &str) -> Error {
    let text = format!(
        "A request with the ID '{id}' is still open. A second question needs an ID of its own."
    );
    Error::new(ErrorKind::InvalidValue, text)
}

/// Closes the scope also when the execution is dropped in the middle.
pub(super) struct Open(pub(super) Arc<Scope>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.close();
    }
}
