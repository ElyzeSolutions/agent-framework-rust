//! One run of a workflow as an agent.

use std::sync::Arc;

use agent_framework_agent::{ForRun, HistoryMode, Providers, RunEnd};
use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    AgentStream, Delivery, Emitter, FinishedTurn, RunRequest, Session, Tool, Turn, Values,
};
use futures_util::StreamExt as _;
use tracing::{debug, warn};

use super::show::Show;
use super::{WorkflowAgent, answers};
use crate::{CheckpointStorage, RunState, RunValues, WorkflowEvent, WorkflowRun};

/// The checkpoints of one run of a [`WorkflowAgent`]. Give it with [`Run::value`](agent_framework_core::Run::value).
///
/// ```no_run
/// # use agent_framework_core::{AgentExt as _, types::Result};
/// # use agent_framework_workflows::{RunCheckpoints, WorkflowAgent};
/// # async fn example(agent: WorkflowAgent, last: String) -> Result<()> {
/// let answer = agent.run("Go on").value(RunCheckpoints::from(last)).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct RunCheckpoints {
    id: Option<String>,
    storage: Option<Arc<dyn CheckpointStorage>>,
}

impl RunCheckpoints {
    /// Uses this storage for this run.
    #[must_use]
    pub fn storage(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.storage = Some(storage);
        self
    }
}

/// Goes on from the checkpoint with this id. A run without messages gives what the workflow still does from there.
impl<T: Into<String>> From<T> for RunCheckpoints {
    fn from(id: T) -> Self {
        Self {
            id: Some(id.into()),
            storage: None,
        }
    }
}

impl std::fmt::Debug for RunCheckpoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCheckpoints")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Makes the stream of a run. Nothing happens before the first read.
pub(super) fn start(agent: WorkflowAgent, request: RunRequest) -> AgentStream {
    let stop = request.stop.clone();
    let mut stream = AgentStream::generate(move |out| async move {
        let is_streamed = request.delivery == Delivery::Streamed;
        let lease = request.session.as_ref().map(Session::begin_run);
        let _lease = lease.transpose()?;
        let (work, turn, providers) = prepare(agent, request).await?;
        let mut show = Show::new(&turn.agent, is_streamed);
        work.run(&turn, &mut show, &out).await?;
        let turn = turn.finish(show.finish()?);
        after(&providers, &turn).await?;
        Ok(turn.answer)
    });
    stream.follow(&stop);
    stream
}

async fn after(providers: &Providers, turn: &FinishedTurn) -> Result<()> {
    let mode = HistoryMode::AtEnd;
    providers
        .after_run(turn, mode, RunEnd::Run, &|| Ok(()))
        .await
}

/// Reads the request and runs the context providers.
async fn prepare(agent: WorkflowAgent, mut request: RunRequest) -> Result<(Work, Turn, Providers)> {
    let middleware = &request.middleware;
    if !(middleware.agent.is_empty() && middleware.chat.is_empty() && middleware.tool.is_empty()) {
        return Err(Error::new(
            ErrorKind::AgentInvalidRequest,
            "A workflow has no place for the middleware of a run. Give it to the agents of the workflow.",
        ));
    }
    // These two are for this workflow, and not for a workflow that is one of its agents.
    let typed = request.values.typed_mut();
    let checkpoints: RunCheckpoints = typed.remove().unwrap_or_default();
    let mut run_values: Option<RunValues> = typed.remove();
    for (name, value) in std::mem::take(request.values.all_json_mut()) {
        run_values = Some(run_values.unwrap_or_default().with(name, value));
    }
    let providers = agent.0.providers.for_run(ForRun {
        has_session: request.session.is_some(),
        ..ForRun::default()
    });
    let mut work = Work {
        is_streamed: request.delivery == Delivery::Streamed,
        tools: request.options.tools.clone(),
        run_values,
        values: request.values.clone(),
        storage: checkpoints.storage.or_else(|| agent.0.storage.clone()),
        checkpoint: checkpoints.id,
        agent,
    };
    if work.checkpoint.is_some() && !work.has_storage() {
        return Err(Error::new(
            ErrorKind::AgentInvalidRequest,
            "A checkpoint storage must be provided when a checkpoint id is provided.",
        ));
    }
    let mut turn = Turn::default();
    turn.agent = work.agent.0.info.clone();
    turn.session = request.session.unwrap_or_default();
    turn.options = request.options;
    turn.input = request.input;
    turn.values = request.values;
    providers.before_run(&mut turn, HistoryMode::AtEnd).await?;
    work.tools.append(&mut turn.tools);
    let middleware = turn.take_middleware();
    if !(turn.instructions.is_empty() && middleware.chat.is_empty() && middleware.tool.is_empty()) {
        warn!(
            workflow = work.agent.workflow().name(),
            "A context provider of a workflow added instructions or middleware. They are not used."
        );
    }
    Ok((work, turn, providers))
}

/// What the workflow gets.
struct Work {
    agent: WorkflowAgent,
    is_streamed: bool,
    tools: Vec<Tool>,
    run_values: Option<RunValues>,
    values: Values,
    storage: Option<Arc<dyn CheckpointStorage>>,
    checkpoint: Option<String>,
}

impl Work {
    fn has_storage(&self) -> bool {
        let settings = &self.agent.workflow().0.settings;
        self.storage.is_some() || settings.storage.is_some()
    }

    async fn run(
        mut self,
        turn: &Turn,
        show: &mut Show,
        out: &Emitter<AgentResponseUpdate>,
    ) -> Result<()> {
        let workflow = self.agent.workflow().clone();
        let has_input = !turn.input.is_empty();
        if let Some(id) = self.checkpoint.take() {
            debug!("Restoring workflow from checkpoint {id}");
            let mut run = workflow.resume().checkpoint(id);
            if !has_input && let Some(values) = self.run_values.take() {
                run = run.values(values);
            }
            // The open requests of the checkpoint come again. The caller knows them when the input has the answers.
            self.read(run, show, out, !has_input).await?;
            if !has_input {
                return Ok(());
            }
        }
        let mut run = match workflow.status() {
            RunState::IdleWithPendingRequests => {
                let answers = answers::read(&turn.input, &workflow.open_requests())?;
                let run = workflow.resume();
                answers
                    .into_iter()
                    .fold(run, |run, (id, answer)| run.answer(id, answer))
            }
            RunState::Idle => {
                let context = turn.context().iter().flat_map(|(_, messages)| messages);
                let input: Vec<Message> = context.chain(&turn.input).cloned().collect();
                workflow.run(input)
            }
            state => {
                let text = format!(
                    "The underlying workflow is in an invalid state to restart: {state:?}. Go on from a checkpoint, or build the \
                     workflow again."
                );
                return Err(Error::new(ErrorKind::Agent, text));
            }
        };
        if let Some(values) = self.run_values.take() {
            run = run.values(values);
        }
        self.read(run, show, out, true).await
    }

    async fn read(
        &self,
        run: WorkflowRun,
        show: &mut Show,
        out: &Emitter<AgentResponseUpdate>,
        with_requests: bool,
    ) -> Result<()> {
        let mut run = run
            .tools(self.tools.iter().cloned())
            .typed_values(self.values.clone());
        if let Some(storage) = &self.storage {
            run = run.storage(Arc::clone(storage));
        }
        let mut events = run.events(self.is_streamed);
        while let Some(event) = events.next().await {
            let event = event?;
            if with_requests || !matches!(event, WorkflowEvent::Request(_)) {
                for update in show.event(&event)? {
                    out.send(update).await;
                }
            }
        }
        Ok(())
    }
}
