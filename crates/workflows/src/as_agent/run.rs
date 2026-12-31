//! One run of a workflow as an agent.

use std::sync::Arc;

use agent_framework_agent::{ForRun, HistoryMode, Providers, RunEnd};
use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{
    AgentStream, Delivery, Emitter, FinishedTurn, RunRequest, Session, Tool, Turn, Values,
};
use futures_util::StreamExt as _;
use tracing::{debug, warn};

use super::WorkflowAgent;
use super::host::{Given, Hosted};
use super::show::Show;
use super::talk::Talk;
use crate::run::Caller;
use crate::{CheckpointStorage, RunValues, WorkflowEvent, WorkflowRun};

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

/// Asks a [`WorkflowAgent`] to tell its reader when a step begins, ends or fails. Give it with
/// [`Run::value`](agent_framework_core::Run::value).
///
/// Each of these events comes as an update without contents, and `raw` of the update has the [`WorkflowEvent`]. The answer at the end is
/// the same as without it. An event can have data that the workflow does not show to its caller, so decide what goes on from there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShowSteps;

/// Makes the stream of a run. Nothing happens before the first read.
pub(super) fn start<W: Hosted>(agent: WorkflowAgent<W>, request: RunRequest) -> AgentStream {
    let stop = request.stop.clone();
    let mut stream = AgentStream::generate(move |out| async move {
        let is_streamed = request.delivery == Delivery::Streamed;
        let lease = request.session.as_ref().map(Session::begin_run);
        let _lease = lease.transpose()?;
        let _hold = agent.workflow().hold()?;
        let (mut work, turn, providers) = prepare(agent, request).await?;
        let mut show = Show::new(&turn.agent, is_streamed, W::ask);
        show.steps = work.shows_steps;
        let (workflow, talk) = (work.agent.workflow().clone(), work.talk.take());
        let played = work.run(&turn, talk.as_ref(), &mut show, &out).await;
        let answer = match played.and_then(|()| show.finish()) {
            Ok(answer) => answer,
            Err(error) => {
                providers.run_failed(turn, &error).await;
                return Err(error);
            }
        };
        let turn = turn.finish(answer);
        after(&providers, &turn).await?;
        if let Some(talk) = talk {
            talk.end(&workflow)?;
        }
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
async fn prepare<W: Hosted>(
    agent: WorkflowAgent<W>,
    mut request: RunRequest,
) -> Result<(Work<W>, Turn, Providers)> {
    if !request.middleware.is_empty() {
        return Err(Error::new(
            ErrorKind::AgentInvalidRequest,
            "A workflow has no place for the middleware of a run. Give it to the agents of the workflow.",
        ));
    }
    // These are for this workflow, and not for a workflow that is one of its agents.
    let typed = request.values.typed_mut();
    let checkpoints: RunCheckpoints = typed.remove().unwrap_or_default();
    let shows_steps = typed.remove::<ShowSteps>().is_some();
    let run_values = take_run_values(&mut request.values);
    let providers = agent.0.providers.for_run(ForRun {
        has_session: request.session.is_some(),
        ..ForRun::default()
    });
    let histories = providers.histories().filter(|history| history.load);
    let histories = histories.map(|history| history.store.id().into()).collect();
    let session = request.session.as_ref();
    let mut work = Work {
        talk: session.map(|session| {
            Talk::new(
                session,
                agent.0.info.name.as_deref().unwrap_or_default(),
                histories,
            )
        }),
        is_streamed: request.delivery == Delivery::Streamed,
        shows_steps,
        tools: request.options.tools.clone(),
        run_values,
        values: request.values.clone(),
        storage: checkpoints.storage.or_else(|| agent.0.storage.clone()),
        checkpoint: checkpoints.id,
        caller: Caller::Session(request.session.as_ref().map(|one| one.id().to_owned())),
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
    if let Some(talk) = &mut work.talk {
        talk.count(&turn);
    }
    work.tools.append(&mut turn.tools);
    // Middleware can protect something, so a run without it must not start.
    if !turn.take_middleware().is_empty() {
        return Err(Error::new(
            ErrorKind::Middleware,
            "A workflow has no place for the middleware of a context provider. Give the provider to the agents of the workflow.",
        ));
    }
    if !turn.instructions.is_empty() {
        // Safe in a log: `title` is the name of the workflow.
        warn!(
            workflow = work.agent.workflow().title(),
            "A context provider of a workflow added instructions. They are not used."
        );
    }
    Ok((work, turn, providers))
}

/// The JSON values of the caller, for the agents of the workflow.
pub(super) fn take_run_values(values: &mut Values) -> Option<RunValues> {
    let mut run_values: Option<RunValues> = values.typed_mut().remove();
    for (name, value) in std::mem::take(values.all_json_mut()) {
        run_values = Some(run_values.unwrap_or_default().with(name, value));
    }
    run_values
}

/// What the workflow gets.
struct Work<W> {
    agent: WorkflowAgent<W>,
    /// Without a session, there is no history.
    talk: Option<Talk>,
    is_streamed: bool,
    shows_steps: bool,
    tools: Vec<Tool>,
    run_values: Option<RunValues>,
    values: Values,
    storage: Option<Arc<dyn CheckpointStorage>>,
    checkpoint: Option<String>,
    caller: Caller,
}

impl<W: Hosted> Work<W> {
    fn has_storage(&self) -> bool {
        self.storage.is_some() || self.agent.workflow().has_storage()
    }

    async fn run(
        mut self,
        turn: &Turn,
        talk: Option<&Talk>,
        show: &mut Show,
        out: &Emitter<AgentResponseUpdate>,
    ) -> Result<()> {
        let workflow = self.agent.workflow().clone();
        let has_input = !turn.input.is_empty();
        let restored = self.checkpoint.is_some();
        if let Some(id) = self.checkpoint.take() {
            debug!("Restoring workflow from checkpoint {id}");
            let run = workflow.go_on().checkpoint(id);
            let values = self.run_values.take_if(|_| !has_input);
            // The open requests of the checkpoint come again. The caller knows them when the input has the answers.
            self.read((run, values), show, out, !has_input).await?;
            if !has_input {
                return talk.map_or(Ok(()), |talk| talk.adopt(&workflow));
            }
        }
        let run = if let Some(answers) = workflow.answers(&turn.input)? {
            let run = workflow.go_on();
            answers
                .into_iter()
                .fold(run, |run, (id, answer)| run.answer(id, answer))
        } else {
            let context = if let Some(talk) = talk {
                talk.before_input(&workflow, turn, restored)?
            } else {
                let context = turn.context().iter().flat_map(|(_, messages)| messages);
                context.cloned().collect()
            };
            workflow.begin(context, turn.input.clone())?
        };
        if let Some(talk) = talk {
            talk.begin(&workflow)?;
        }
        let values = self.run_values.take();
        self.read((run, values), show, out, true).await
    }

    async fn read(
        &self,
        (run, run_values): (WorkflowRun<W>, Option<RunValues>),
        show: &mut Show,
        out: &Emitter<AgentResponseUpdate>,
        with_requests: bool,
    ) -> Result<()> {
        let given = Given {
            run_values,
            values: self.values.clone(),
            tools: self.tools.clone(),
        };
        let mut run = W::give(run, given).caller(self.caller.clone());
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
