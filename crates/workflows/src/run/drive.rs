//! The life of a run: input, rounds, end.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Emitter, ResponseStream};
use serde_json::Value;
use tracing::warn;

use super::{Caller, Runs, SESSION, WorkflowResult, WorkflowRun, WorkflowStream};
use crate::agent::RUN_VALUES;
use crate::board::{Board, RunFacts};
use crate::runner::{Progress, RunnerContext, restore_error, show_while};
use crate::spans::Work;
use crate::{
    CheckpointStorage, DataType, DataValue, ErrorDetails, RequestInfo, RunState, RunValues,
    Workflow, WorkflowEvent, WorkflowMessage, internal_source,
};

impl Runs for Workflow {
    fn title(&self) -> &str {
        self.name()
    }

    fn start(run: WorkflowRun, streaming: bool) -> WorkflowStream {
        let stop = run.stop.clone();
        let mut stream = ResponseStream::generate(move |out| async move {
            run.check()?;
            let turn = Turn::take(&run.workflow, &run.caller)?;
            let mut result = WorkflowResult::default();
            let mut asked = false;
            // The inner stream shows all events of the workflow. This part copies them for the result.
            let drive = Drive::new(run, streaming);
            let work = drive.span();
            let span = work.span();
            let inner = ResponseStream::<_, ()>::generate(move |out| drive.run(out));
            // The span is active only while the workflow works, not between two reads.
            let mut inner = inner.scope(move || span.clone().entered());
            while let Some(event) = futures_util::StreamExt::next(&mut inner).await {
                let event = event.inspect_err(|error| work.ended(Some(error)))?;
                let first_request = !asked && matches!(event, WorkflowEvent::Request(_));
                result.add(&event);
                out.send(event).await;
                if first_request {
                    asked = true;
                    let state = RunState::InProgressPendingRequests;
                    turn.0.0.engine.progress().status = state;
                    let event = WorkflowEvent::Status { state };
                    result.add(&event);
                    out.send(event).await;
                }
            }
            work.ended(None);
            Ok(result)
        });
        if let Some(stop) = &stop {
            stream.follow(stop);
        }
        stream
    }
}

const BUSY: &str =
    "Workflow is already running; concurrent runs are not allowed on the same instance.";

/// One agent works with the workflow. It looks at the state before its run and after it, so nobody else can run in between.
#[must_use = "others can run the workflow when this value is dropped"]
pub struct Hold(Workflow);

impl Hold {
    pub(crate) fn take(workflow: &Workflow) -> Result<Self> {
        let mut progress = workflow.0.engine.progress();
        if progress.running || progress.held {
            return Err(Error::new(ErrorKind::Workflow, BUSY));
        }
        progress.held = true;
        drop(progress);
        Ok(Self(workflow.clone()))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.0.engine.progress().held = false;
    }
}

/// A workflow has one run at a time. The turn ends also when the run is dropped.
pub(crate) struct Turn(Workflow);

impl Turn {
    pub(crate) fn take(workflow: &Workflow, caller: &Caller) -> Result<Self> {
        let mut progress = workflow.0.engine.progress();
        // Only an agent runs for a session, and it holds the workflow.
        let is_holder = matches!(caller, Caller::Session(_));
        if progress.running || (progress.held && !is_holder) {
            return Err(Error::new(ErrorKind::Workflow, BUSY));
        }
        progress.running = true;
        let Progress {
            baseline,
            last_checkpoint,
            ..
        } = &mut *progress;
        baseline.clone_from(last_checkpoint);
        drop(progress);
        Ok(Self(workflow.clone()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut progress = self.0.0.engine.progress();
        progress.running = false;
        if matches!(
            progress.status,
            RunState::InProgress | RunState::InProgressPendingRequests
        ) {
            progress.status = RunState::Cancelled;
        }
    }
}

struct Drive {
    run: WorkflowRun,
    context: RunnerContext,
    storage: Option<Arc<dyn CheckpointStorage>>,
}

impl Drive {
    fn new(mut run: WorkflowRun, streaming: bool) -> Self {
        let workflow = run.workflow.clone();
        let inner = &workflow.0;
        let facts = RunFacts {
            streaming,
            tools: run.tools.clone(),
            values: run.take_run_values(inner.settings.telemetry.as_ref()),
            options: run.options.clone(),
            designation: Arc::clone(&inner.designation),
            sensitive: inner.settings.sensitive,
            hidden: inner.settings.hidden,
            live: true,
        };
        let context = RunnerContext {
            board: Arc::clone(&inner.board),
            facts: Arc::new(facts),
        };
        let storage = run
            .storage
            .clone()
            .or_else(|| inner.settings.storage.clone());
        Self {
            run,
            context,
            storage,
        }
    }

    fn workflow(&self) -> &Workflow {
        &self.run.workflow
    }

    /// The span of the whole run.
    fn span(&self) -> Work {
        let (workflow, facts) = (self.workflow(), &self.context.facts);
        let name = workflow.0.settings.name.as_deref();
        let (id, description) = (Some(workflow.id()), workflow.description());
        facts.spans().run(id, name, description, &facts.values)
    }

    async fn run(self, out: Emitter<WorkflowEvent>) -> Result<()> {
        self.before()?;
        out.send(WorkflowEvent::Started).await;
        self.set_state(RunState::InProgress, &out).await;
        let result = self.work(&out).await;
        while let Some(event) = self.context.board.next_event() {
            out.send(event).await;
        }
        let Err(error) = result else {
            let open = !self.context.requests().is_empty();
            let state = if open {
                RunState::IdleWithPendingRequests
            } else {
                RunState::Idle
            };
            self.set_state(state, &out).await;
            return Ok(());
        };
        let details = ErrorDetails::new(&error, self.context.facts.is_sensitive());
        out.send(WorkflowEvent::Failed { details }).await;
        self.set_state(RunState::Failed, &out).await;
        Err(error)
    }

    async fn set_state(&self, state: RunState, out: &Emitter<WorkflowEvent>) {
        self.workflow().0.engine.progress().status = state;
        out.send(WorkflowEvent::Status { state }).await;
    }

    /// The checks that fail before anything happens.
    fn before(&self) -> Result<()> {
        let board = &self.context.board;
        let has_message = self.run.message.is_some();
        if has_message && board.has_messages() {
            return Err(Error::new(
                ErrorKind::Workflow,
                "Cannot start a new run with a message while in-flight executor messages remain from a prior run. Resume from a \
                 checkpoint or build the workflow again.",
            ));
        }
        let open = board.requests().len();
        if open > 0 && self.run.checkpoint_id.is_none() {
            let owner = self.workflow().0.engine.progress().owner.clone();
            self.run.caller.check(owner.as_deref())?;
        }
        if open > 0 && (has_message || self.run.checkpoint_id.is_some()) {
            let what = if has_message {
                "a fresh message"
            } else {
                "a checkpoint restore"
            };
            // Safe in a log: `what` is a text of this function, and `open` is a number.
            warn!(
                "Workflow {} received {what} while {open} request_info event(s) are still pending from an unfinished \
                 request/response cycle. Deliver responses to complete the pending cycle before starting new input.",
                self.workflow().id()
            );
        }
        if self.run.checkpoint_id.is_none() && !self.run.answers.is_empty() {
            self.read_answers()?;
        }
        Ok(())
    }

    async fn work(&self, out: &Emitter<WorkflowEvent>) -> Result<()> {
        let engine = &self.workflow().0.engine;
        self.context.board.drop_events();
        engine.settle_joins(&self.context);
        engine
            .progress()
            .restored
            .clone_from(&self.run.checkpoint_id);
        if self.run.checkpoint_id.is_none() {
            let mut progress = engine.progress();
            let before = progress.owner.take();
            let before = before.filter(|_| !self.context.requests().is_empty());
            progress.owner = self.run.caller.owner(before);
        }
        if let Some(message) = &self.run.message {
            self.take_values()?;
            engine.progress().iteration = 0;
            self.start_with(message)?;
            self.save().await;
        }
        if let Some(id) = &self.run.checkpoint_id {
            self.restore(id).await?;
            engine.settle_joins(&self.context);
        }
        if self.run.message.is_none() && self.run.run_values.is_some() {
            self.take_values()?;
        }
        // A wrong answer must not leave half of the work, so all answers are read before a request goes.
        let answers = if self.run.answers.is_empty() {
            Vec::new()
        } else {
            self.read_answers()?
        };
        if !self.run.cancelled.is_empty() {
            // They close before the reader gets an event. A checkpoint can have brought them back, and nobody may see them now.
            let gone = Gone::close(&self.context.board, self.cancelled());
            show_while(self.cancel(gone), &self.context, out).await?;
        }
        if !answers.is_empty() {
            for message in answers {
                if let Some(request) = &message.request {
                    self.context.board.close_request(&request.request_id);
                }
                self.context.send(message);
            }
            self.save().await;
        }
        engine
            .run(&self.context, out, &|| Box::pin(self.save()))
            .await
    }

    /// Puts the values of the run into the shared state. The values of an earlier message do not count for a new one.
    fn take_values(&self) -> Result<()> {
        let state = self.context.state();
        let values = match self.run.run_values.clone() {
            Some(values) => values.resolve(self.workflow().graph())?,
            None if state.has(RUN_VALUES) => RunValues::new(),
            None => return Ok(()),
        };
        let values = serde_json::to_value(values)?;
        state.import(JsonMap::from_iter([(RUN_VALUES.to_owned(), values)]));
        Ok(())
    }

    fn start_with(&self, message: &DataValue) -> Result<()> {
        let workflow = self.workflow();
        let start = workflow.start_id();
        let entry = WorkflowMessage::new(message.clone(), internal_source(start)).to(start);
        let types = workflow.input_types();
        let executor = workflow.graph().executor(start);
        if !executor.is_some_and(|executor| executor.can_handle(&entry)) {
            let text = format!(
                "Start executor '{start}' cannot handle input of type '{}'. Expected input types: {}.",
                message.data_type(),
                crate::graph::list(&types)
            );
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        self.context.send(entry);
        Ok(())
    }

    async fn save(&self) {
        if let Some(storage) = &self.storage {
            let inner = &self.workflow().0;
            let (graph, signature) = (&inner.graph, &inner.signature_hash);
            inner
                .engine
                .save(
                    self.workflow().name(),
                    graph,
                    signature,
                    &self.context,
                    &**storage,
                )
                .await;
        }
    }

    async fn restore(&self, id: &str) -> Result<()> {
        let Some(storage) = &self.storage else {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Cannot restore from checkpoint: either provide a storage for the run or build the workflow with one.",
            ));
        };
        let loaded = storage.load(id).await;
        let checkpoint = loaded.map_err(|error| restore_error(id, error))?;
        let owner = checkpoint.metadata.get(SESSION);
        let owner = owner.and_then(Value::as_str).map(str::to_owned);
        if !checkpoint.pending_request_info_events.is_empty() {
            self.run.caller.check(owner.as_deref())?;
        }
        self.workflow().apply(checkpoint, &self.context).await?;
        self.workflow().0.engine.progress().owner = self.run.caller.owner(owner);
        Ok(())
    }

    /// Checks all answers. One wrong answer refuses all of them, so nothing is lost.
    fn read_answers(&self) -> Result<Vec<WorkflowMessage>> {
        let requests = self.context.requests();
        if requests.is_empty() {
            let text = "No pending requests found in workflow context.";
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        let mut messages = Vec::with_capacity(self.run.answers.len());
        let cancelled = self.cancelled();
        for (id, answer) in &self.run.answers {
            if cancelled.iter().any(|gone| gone.request_id == *id) {
                let text = format!("The run answers the request {id} and also takes it back.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            let request = requests.iter().find(|open| open.request_id == *id);
            let request = request.ok_or_else(|| {
                let text = format!("Response provided for unknown request ID: {id}");
                Error::new(ErrorKind::InvalidValue, text)
            })?;
            let answer = fit_answer(answer, &request.response_type);
            self.workflow().check_reply(request, &answer)?;
            messages.push(WorkflowMessage::answer(request.clone(), answer));
        }
        Ok(messages)
    }

    /// The requests to take back. A model cannot go on when one of its calls for a computer has no screen, so the other requests of the
    /// same executor go too.
    fn cancelled(&self) -> Vec<RequestInfo> {
        let mut requests = self.context.requests();
        let is_chosen = |request: &RequestInfo| self.run.cancelled.contains(&request.request_id);
        let is_computer = |request: &RequestInfo| {
            let content = request.data.get::<Content>();
            content.is_some_and(|content| content.as_computer_call().is_some())
        };
        let chosen = requests.iter().filter(|request| is_chosen(request));
        let batches: BTreeSet<String> = chosen
            .filter(|request| is_computer(request))
            .map(|request| request.source_executor_id.clone())
            .collect();
        requests
            .retain(|request| is_chosen(request) || batches.contains(&request.source_executor_id));
        requests
    }

    /// Tells the executors which of their requests nobody will answer. After an error, the ones that did not hear it are open again.
    async fn cancel(&self, mut gone: Gone<'_>) -> Result<()> {
        let mut result = Ok(());
        let mut has_told = false;
        while let Some(request) = gone.left.first() {
            let graph = self.workflow().graph();
            if let Some(executor) = graph.executor(&request.source_executor_id) {
                let context = &self.context;
                let told = executor.cancel(request.clone(), &context.board, &context.facts);
                result = told.await;
                if result.is_err() {
                    break;
                }
            }
            gone.told();
            has_told = true;
        }
        drop(gone);
        if result.is_ok() || has_told {
            self.save().await;
        }
        result
    }
}

/// Requests that are closed, and whose executors do not know it yet. When nobody tells them, because of an error or a dropped run, the
/// requests open again: else no later run could take them back or answer them.
struct Gone<'a> {
    board: &'a Board,
    /// The open requests before.
    before: Vec<RequestInfo>,
    left: Vec<RequestInfo>,
}

impl<'a> Gone<'a> {
    fn close(board: &'a Board, requests: Vec<RequestInfo>) -> Self {
        let before = board.requests();
        for request in &requests {
            board.close_request(&request.request_id);
        }
        Self {
            board,
            before,
            left: requests,
        }
    }

    /// The executor of the first one took it back.
    fn told(&mut self) {
        self.board.state.commit();
        self.left.remove(0);
    }
}

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        if !self.left.is_empty() {
            self.board.state.discard();
            self.board.reopen(&self.before, &self.left);
        }
    }
}

/// A person often answers with plain text where a content is needed.
pub(crate) fn fit_answer(answer: &DataValue, wanted: &DataType) -> DataValue {
    if *wanted == <Content as crate::WorkflowData>::data_type()
        && let Some(text) = answer.get::<String>()
    {
        return DataValue::new(Content::text(text));
    }
    answer.clone()
}
