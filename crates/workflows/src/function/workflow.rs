//! A workflow that is one async function.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Emitter, ResponseStream};
use serde_json::{Value, json};
use tracing::{Instrument as _, warn};

use super::context::{RunContext, mismatch};
use super::drive::{Driver, End, Work};
use super::place::{Replay, Run, Wishes};
use crate::checkpoint::checkpoint_error;
use crate::graph::{canonical, sha256};
use crate::run::{Runs, fit_answer};
use crate::spans::{Hidden, Spans};
use crate::{
    BoxError, CheckpointStorage, DataType, DataValue, ErrorDetails, RequestInfo, RunState,
    WorkflowData, WorkflowEvent, WorkflowResult, WorkflowRun, WorkflowStream,
};

type Function = dyn Fn(&DataValue, RunContext) -> Result<Work> + Send + Sync;

/// What the function of a workflow can return: a value that becomes the output of the workflow, or `()` for no output.
pub trait FunctionOutput: Send + 'static {
    /// The output, if there is one.
    fn into_output(self) -> Option<DataValue>;
}

impl FunctionOutput for () {
    fn into_output(self) -> Option<DataValue> {
        None
    }
}

impl<T: WorkflowData> FunctionOutput for T {
    fn into_output(self) -> Option<DataValue> {
        let value = self.into_value();
        // `None` is no output.
        let empty = value.to_json().is_ok_and(|json| json.is_null());
        (!empty).then_some(value)
    }
}

/// Collects the settings of a [`FunctionWorkflow`].
#[derive(Clone)]
#[must_use]
pub struct FunctionWorkflowBuilder {
    name: Arc<str>,
    version: String,
    description: Option<String>,
    input: DataType,
    function: Arc<Function>,
    storage: Option<Arc<dyn CheckpointStorage>>,
    sensitive: Option<bool>,
    telemetry: Option<Telemetry>,
}

impl FunctionWorkflowBuilder {
    /// What the workflow is for.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The version of the function. Checkpoints of another version are refused. Change it when the order of the steps changes.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Saves a checkpoint after each step and at the end of each run.
    pub fn checkpoints(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Puts the texts of errors into the events of failures, or keeps them out. Without this call the switch for private data of the
    /// [`Telemetry`] decides.
    pub const fn sensitive_data(mut self, allowed: bool) -> Self {
        self.sensitive = Some(allowed);
        self
    }

    /// Uses these switches for the span of each run without its own ones.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Makes the workflow. Each one has its own open questions, so make one for each conversation.
    #[must_use]
    pub fn build(self) -> FunctionWorkflow {
        let signature = json!({"workflow": *self.name, "version": self.version});
        FunctionWorkflow(Arc::new(Inner {
            signature: sha256(&canonical(&signature)),
            settings: self,
            progress: Mutex::default(),
        }))
    }
}

impl std::fmt::Debug for FunctionWorkflowBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FunctionWorkflowBuilder")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// A workflow that is one async function.
///
/// Each part with an effect is a [`Step`](crate::Step). When the function asks the outside, the run ends. The next run with the
/// answer starts the function again. Finished steps then give their kept results.
///
/// All clones are the same workflow. It has one run at a time.
///
/// ```
/// use agent_framework_workflows::{FunctionWorkflow, RunContext, Step};
///
/// # async fn example() -> Result<(), agent_framework_core::types::Error> {
/// let write = Step::new("write", |topic: String, _: RunContext| async move {
///     Ok(format!("A text about {topic}"))
/// });
/// let workflow = FunctionWorkflow::builder("review", move |topic: String, run: RunContext| {
///     let write = write.clone();
///     async move {
///         let draft = run.step(&write, topic).await?;
///         let answer: String = run.ask_with_id("review", draft.clone()).await?;
///         Ok(format!("{draft}: {answer}"))
///     }
/// })
/// .build();
/// let paused = workflow.run("rust".to_owned()).await?;
/// assert_eq!(paused.requests()[0].request_id, "review");
/// let result = workflow.resume().answer("review", "good".to_owned()).await?;
/// assert_eq!(result.outputs::<String>(), ["A text about rust: good"]);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FunctionWorkflow(Arc<Inner>);

struct Inner {
    settings: FunctionWorkflowBuilder,
    signature: String,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    running: bool,
    /// What the last run left when it ended with a question.
    paused: Option<Replay>,
}

impl FunctionWorkflow {
    /// Starts a workflow with this name around an async function.
    pub fn builder<I, T, F, R>(name: impl Into<Arc<str>>, function: F) -> FunctionWorkflowBuilder
    where
        I: WorkflowData,
        T: FunctionOutput,
        F: Fn(I, RunContext) -> R + Send + Sync + 'static,
        R: Future<Output = Result<T, BoxError>> + Send + 'static,
    {
        let name = name.into();
        let workflow = Arc::clone(&name);
        let function = move |input: &DataValue, run: RunContext| -> Result<Work> {
            let Some(input) = input.get::<I>() else {
                let (found, wanted) = (input.data_type(), I::data_type());
                let text = format!(
                    "Workflow '{workflow}' cannot handle input of type '{found}'. Expected input type: {wanted}."
                );
                return Err(Error::new(ErrorKind::Workflow, text));
            };
            let work = function(input, run.clone());
            Ok(Box::pin(
                run.scope(async move { Ok(work.await?.into_output()) }),
            ))
        };
        FunctionWorkflowBuilder {
            name,
            version: String::new(),
            description: None,
            input: I::data_type(),
            function: Arc::new(function),
            storage: None,
            sensitive: None,
            telemetry: None,
        }
    }

    /// Runs the function with a new message. See [`WorkflowRun`].
    pub fn run(&self, message: impl WorkflowData) -> WorkflowRun<Self> {
        WorkflowRun::new(self, Some(message.into_value()))
    }

    /// Goes on with answers to open requests, or from a checkpoint. See [`WorkflowRun`].
    pub fn resume(&self) -> WorkflowRun<Self> {
        WorkflowRun::new(self, None)
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.settings.name
    }

    /// What the workflow is for.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.0.settings.description.as_deref()
    }

    /// What the function takes.
    #[must_use]
    pub fn input_type(&self) -> &DataType {
        &self.0.settings.input
    }

    /// The fingerprint of name and version. A checkpoint fits only a workflow with the same one.
    #[must_use]
    pub fn signature_hash(&self) -> &str {
        &self.0.signature
    }

    pub(crate) fn has_storage(&self) -> bool {
        self.0.settings.storage.is_some()
    }

    /// The requests that wait for an answer.
    #[must_use]
    pub fn open_requests(&self) -> Vec<RequestInfo> {
        let progress = self.progress();
        let paused = progress.paused.iter();
        paused
            .flat_map(|paused| paused.requests.values().cloned())
            .collect()
    }

    fn progress(&self) -> MutexGuard<'_, Progress> {
        let progress = self.0.progress.lock();
        progress.unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for FunctionWorkflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FunctionWorkflow")
            .field("name", &self.0.settings.name)
            .finish_non_exhaustive()
    }
}

impl Runs for FunctionWorkflow {
    fn title(&self) -> &str {
        self.name()
    }

    fn start(run: WorkflowRun<Self>, streaming: bool) -> WorkflowStream {
        let stop = run.stop.clone();
        let mut stream = ResponseStream::generate(move |out| async move {
            run.check()?;
            let _turn = Turn::take(&run.workflow)?;
            drive(run, streaming, Report::new(out)).await
        });
        if let Some(stop) = &stop {
            stream.follow(stop);
        }
        stream
    }
}

/// Shows each event to the reader and keeps it for the result.
struct Report {
    out: Emitter<WorkflowEvent>,
    result: WorkflowResult,
}

impl Report {
    fn new(out: Emitter<WorkflowEvent>) -> Self {
        let result = WorkflowResult::default();
        Self { out, result }
    }

    async fn send(&mut self, event: WorkflowEvent) {
        self.result.add(&event);
        self.out.send(event).await;
    }

    async fn state(&mut self, state: RunState) {
        self.send(WorkflowEvent::Status { state }).await;
    }
}

async fn drive(
    mut run: WorkflowRun<FunctionWorkflow>,
    streaming: bool,
    mut report: Report,
) -> Result<WorkflowResult> {
    let workflow = run.workflow.clone();
    let settings = &workflow.0.settings;
    let storage = run.storage.clone().or_else(|| settings.storage.clone());
    let replay = begin(&run, storage.as_ref()).await?;
    let mut shared = Run::new(
        Arc::clone(&settings.name),
        workflow.0.signature.clone(),
        replay.clone(),
    );
    let values = run.take_run_values(settings.telemetry.as_ref());
    let telemetry = Telemetry::of(&values).clone();
    let sensitive = settings.sensitive;
    let sensitive = sensitive.unwrap_or_else(|| telemetry.is_sensitive());
    let (name, description) = (Some(workflow.name()), workflow.description());
    let spans = Spans::new(&telemetry, Hidden::default());
    let span = spans.run(None, name, description, &values);
    shared.values = values;
    shared.wishes = Wishes {
        streaming,
        sensitive,
        saves: storage.is_some(),
    };
    let shared = Arc::new(shared);
    let context = RunContext::new(Arc::clone(&shared));
    let work = span.span();
    let work = work.in_scope(|| (settings.function)(&replay.message, context));
    let work = work.inspect_err(|error| span.ended(Some(error)))?;
    let mut driver = Driver::new(Arc::clone(&shared), work, storage, run.checkpoint_id);

    report.send(WorkflowEvent::Started).await;
    report.state(RunState::InProgress).await;
    while let Some(event) = driver.next().instrument(span.span()).await {
        let request = matches!(event, WorkflowEvent::Request(_));
        report.send(event).await;
        if request {
            report.state(RunState::InProgressPendingRequests).await;
        }
    }
    let (saved, end) = driver.end().instrument(span.span()).await;
    let failure = match (saved, end) {
        (Err(error), _) | (Ok(()), Some(End::Failed(error))) => error,
        (Ok(()), Some(End::Done(output))) => {
            if let Some(data) = output {
                let executor_id = Arc::clone(&settings.name);
                report
                    .send(WorkflowEvent::Output { executor_id, data })
                    .await;
            }
            workflow.progress().paused = None;
            report.state(RunState::Idle).await;
            span.ended(None);
            return Ok(report.result);
        }
        (Ok(()), Some(End::Paused) | None) => {
            let paused = shared.lock().replay.clone();
            workflow.progress().paused = Some(paused);
            report.state(RunState::IdleWithPendingRequests).await;
            span.ended(None);
            return Ok(report.result);
        }
    };
    let details = ErrorDetails::new(&failure, sensitive);
    report.send(WorkflowEvent::Failed { details }).await;
    report.state(RunState::Failed).await;
    span.ended(Some(&failure));
    Err(failure)
}

/// Finds what the run starts with: the new message, the last pause or a checkpoint.
async fn begin(
    run: &WorkflowRun<FunctionWorkflow>,
    storage: Option<&Arc<dyn CheckpointStorage>>,
) -> Result<Replay> {
    let workflow = &run.workflow;
    let paused = workflow.progress().paused.clone();
    if let Some(paused) = paused.as_ref().filter(|_| run.answers.is_empty()) {
        let what = if run.message.is_some() {
            "a fresh message"
        } else {
            "a checkpoint restore"
        };
        // Safe in a log: `what` is a text of this function.
        warn!(
            "Workflow {} received {what} while {} request_info event(s) are still pending from an unfinished request/response cycle. \
             Deliver responses to complete the pending cycle before starting new input.",
            workflow.name(),
            paused.requests.len()
        );
    }
    let mut replay = if let Some(id) = &run.checkpoint_id {
        let storage = storage.ok_or_else(|| {
            invalid(
                "Cannot restore from checkpoint: either provide a storage for the run or build the workflow with one."
                    .to_owned(),
            )
        })?;
        load(workflow, storage, id).await?
    } else if let Some(message) = &run.message {
        Replay::new(message.clone())
    } else {
        // Without a pause nothing is open, and the check of the answers says it.
        paused.unwrap_or_else(|| Replay::new(DataValue::json(Value::Null)))
    };
    if !replay.requests.is_empty() {
        run.caller.check(replay.owner.as_deref())?;
    }
    take_answers(run, &mut replay)?;
    replay.owner = run.caller.owner(replay.owner.take());
    // The function asks again for each answer that is still missing.
    replay.requests.clear();
    Ok(replay)
}

async fn load(
    workflow: &FunctionWorkflow,
    storage: &Arc<dyn CheckpointStorage>,
    id: &str,
) -> Result<Replay> {
    let checkpoint = storage.load(id).await?;
    if checkpoint.graph_signature_hash != workflow.0.signature {
        return Err(checkpoint_error(format!(
            "Checkpoint '{id}' was created by a different version of workflow '{}' and is not compatible with the current version.",
            checkpoint.workflow_name
        )));
    }
    Replay::restore(checkpoint).map_err(|error| crate::runner::restore_error(id, error))
}

/// An answer counts only for a question that somebody saw, and only one time. So nobody can agree to something in advance. The same
/// answer can come again: a caller can send all answers of a conversation each time.
fn take_answers(run: &WorkflowRun<FunctionWorkflow>, replay: &mut Replay) -> Result<()> {
    let is_open = |(id, _): &(String, DataValue)| replay.requests.contains_key(id);
    if !run.answers.is_empty() && !run.answers.iter().any(is_open) {
        return Err(not_asked(run, replay));
    }
    for (id, answer) in &run.answers {
        let Some(request) = replay.requests.get(id) else {
            match replay.answers.get(id) {
                Some(earlier) if earlier == answer => continue,
                Some(_) => {
                    let text = format!("The request '{id}' already has another answer.");
                    return Err(invalid(text));
                }
                None => return Err(not_asked(run, replay)),
            }
        };
        let wanted = &request.response_type;
        if !fit_answer(answer, wanted).data_type().can_fit(wanted) {
            return Err(mismatch(id, wanted, answer));
        }
        replay.answers.insert(id.clone(), answer.clone());
    }
    Ok(())
}

/// The error for answers to questions that are not open.
fn not_asked(run: &WorkflowRun<FunctionWorkflow>, replay: &Replay) -> Error {
    let name = run.workflow.name();
    let open: Vec<&str> = replay.requests.keys().map(String::as_str).collect();
    let ids = run.answers.iter().map(|(id, _)| id.as_str());
    let ids = Value::from(ids.filter(|id| !open.contains(id)).collect::<Vec<_>>());
    if open.is_empty() {
        return invalid(format!(
            "The responses {ids} do not correspond to any pending request of workflow '{name}'. The workflow has no pending \
             request_info events."
        ));
    }
    let open = Value::from(open);
    invalid(format!(
        "The responses {ids} do not answer any of the pending requests {open} of workflow '{name}'."
    ))
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

/// A workflow has one run at a time. The turn ends also when the run is dropped.
struct Turn(FunctionWorkflow);

impl Turn {
    fn take(workflow: &FunctionWorkflow) -> Result<Self> {
        let mut progress = workflow.progress();
        if progress.running {
            let text = "Workflow is already running; concurrent runs are not allowed on the same instance.";
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        progress.running = true;
        drop(progress);
        Ok(Self(workflow.clone()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.progress().running = false;
    }
}
