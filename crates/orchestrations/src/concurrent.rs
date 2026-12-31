//! All participants at the same time.

use std::sync::Arc;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result, Role};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorRequest, AgentExecutorResponse, BoxError, Context, Executor,
    HistoryKeeper, Workflow, WorkflowBuilder, WorkflowData,
};
use tracing::warn;

use crate::approval::{AgentApproval, Approvals, approval_settings};
use crate::input::on_input;
use crate::invalid;
use crate::participant::{self, Participant};
use crate::settings::{Settings, Usual, shared_settings};

/// Builds a workflow in which all participants get the same input at the same time. Nobody sees the answer of another one.
///
/// When all have answered, an aggregator joins the answers, and its output is the output of the workflow. The usual one gives an
/// [`AgentResponse`] with the last message of each participant, in the order of the participants.
///
/// When one participant fails, the others stop, and the run fails with the error of this participant. After it, go on from a checkpoint or
/// build a new workflow.
///
/// ```
/// # use std::sync::Arc;
/// # use agent_framework_core::{Agent, types::Result};
/// # use agent_framework_orchestrations::ConcurrentBuilder;
/// # use agent_framework_workflows::Workflow;
/// # fn example(lawyer: Arc<dyn Agent>, engineer: Arc<dyn Agent>) -> Result<Workflow> {
/// ConcurrentBuilder::new([&lawyer, &engineer])
///     .aggregate("join", |answers| async move {
///         let texts: Vec<_> = answers.iter().map(|one| one.agent_response.text()).collect();
///         Ok(texts.join("\n\n"))
///     })
///     .build()
/// # }
/// ```
#[derive(Clone)]
#[must_use = "`build` makes the workflow"]
pub struct ConcurrentBuilder {
    participants: Vec<Participant>,
    settings: Settings,
    approvals: Approvals,
    aggregator: Option<Executor>,
    error: Option<Error>,
}

shared_settings!(ConcurrentBuilder);
approval_settings!(ConcurrentBuilder);

impl ConcurrentBuilder {
    /// Starts with the participants. An executor of your own takes an [`AgentExecutorRequest`] and sends an [`AgentExecutorResponse`].
    pub fn new<P: Into<Participant>>(participants: impl IntoIterator<Item = P>) -> Self {
        Self {
            participants: participants.into_iter().map(Into::into).collect(),
            settings: Settings::default(),
            approvals: Approvals::None,
            aggregator: None,
            error: None,
        }
    }

    /// Joins the answers with this executor. It takes `Vec<AgentExecutorResponse>` and yields the output of the workflow.
    pub fn aggregator(mut self, aggregator: &Executor) -> Self {
        if self.aggregator.is_some() {
            let text = "aggregator() has already been called on this builder.";
            self.error.get_or_insert_with(|| invalid(text));
        }
        self.aggregator = Some(aggregator.clone());
        self
    }

    /// Joins the answers with this function, in an executor with this id. Its result is the output of the workflow.
    pub fn aggregate<T, F, R>(mut self, id: impl Into<Arc<str>>, join: F) -> Self
    where
        T: WorkflowData,
        F: Fn(Vec<AgentExecutorResponse>) -> R + Send + Sync + 'static,
        R: Future<Output = Result<T, BoxError>> + Send + 'static,
    {
        let join = Arc::new(join);
        let aggregator = Executor::function(
            id,
            move |answers: Vec<AgentExecutorResponse>, ctx: Context<(), T>| {
                let join = Arc::clone(&join);
                async move {
                    ctx.output(join(answers).await?);
                    Ok(())
                }
            },
        );
        match aggregator {
            Ok(aggregator) => self.aggregator(&aggregator),
            Err(error) => {
                self.error.get_or_insert(error);
                self
            }
        }
    }

    fn executor(&self, participant: &Participant) -> Result<Executor> {
        match participant {
            Participant::Executor(executor) => Ok(executor.clone()),
            Participant::Agent(agent) if self.approvals.has(agent) => {
                AgentApproval::new(Arc::clone(agent)).build()
            }
            Participant::Agent(agent) => AgentExecutor::new(Arc::clone(agent)).build(),
        }
    }

    /// Makes the workflow. Each call makes a new one, and its agents start with new sessions.
    ///
    /// # Errors
    ///
    /// There are no participants, one is there two times, there are two aggregators, a setting names a participant that is not there,
    /// or the parts do not fit together.
    pub fn build(&self) -> Result<Workflow> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        participant::check(&self.participants)?;
        self.approvals.check(&self.participants)?;
        let executors = self.participants.iter().map(|one| self.executor(one));
        let executors = executors.collect::<Result<Vec<_>>>()?;
        let dispatcher = dispatcher()?;
        let aggregator = match &self.aggregator {
            Some(aggregator) => aggregator.clone(),
            None => usual_aggregator()?,
        };
        let extra = std::slice::from_ref(&aggregator);
        let builder = self.settings.start(
            (
                features::ORCHESTRATION_CONCURRENT,
                "Concurrent",
                HistoryKeeper::Anew,
            ),
            &dispatcher,
            &executors,
            Usual::None,
            extra,
        )?;
        let builder = match executors.as_slice() {
            [only] => connect_one(builder, &dispatcher, only, &aggregator)?,
            all => builder.fan_out(&dispatcher, all).fan_in(all, &aggregator),
        };
        builder.build()
    }
}

/// Fan-out and fan-in need two executors. One participant alone goes through an executor that makes a list of its answer.
fn connect_one(
    builder: WorkflowBuilder,
    dispatcher: &Executor,
    only: &Executor,
    aggregator: &Executor,
) -> Result<WorkflowBuilder> {
    type List = Context<Vec<AgentExecutorResponse>>;
    let list = |answer: AgentExecutorResponse, ctx: List| async move {
        ctx.send(vec![answer]);
        Ok(())
    };
    let list = Executor::function("only-answer", list)?;
    Ok(builder.chain([dispatcher, only, &list, aggregator]))
}

/// Gives the input to all participants.
fn dispatcher() -> Result<Executor> {
    type Out = Context<AgentExecutorRequest>;
    let pass_on = |request: AgentExecutorRequest, ctx: Out| async move {
        ctx.send(request);
        Ok(())
    };
    let ask = |messages: Vec<Message>, ctx: Out| async move {
        ctx.send(AgentExecutorRequest::new(messages));
        Ok(())
    };
    let build = Executor::builder("dispatcher").kind("DispatchToAllParticipants");
    on_input(build.on(pass_on), ask).build()
}

/// Gives the last message of each participant.
fn usual_aggregator() -> Result<Executor> {
    let join = |answers: Vec<AgentExecutorResponse>, ctx: Context<(), AgentResponse>| async move {
        ctx.output(last_messages(answers)?);
        Ok(())
    };
    Executor::builder("aggregator")
        .kind("AggregateAgentConversations")
        .on(join)
        .build()
}

fn last_messages(answers: Vec<AgentExecutorResponse>) -> Result<AgentResponse> {
    let is_answer = |message: &Message| message.role == Role::ASSISTANT;
    let mut messages = Vec::with_capacity(answers.len());
    for answer in answers {
        // The conversation can have old answers from before this run, so only the answer itself counts.
        let mut own = answer.agent_response.messages.into_iter().rev();
        if let Some(mut message) = own.find(is_answer) {
            // The reader of the joined answer must know who says what.
            message.author_name.get_or_insert(answer.executor_id);
            messages.push(message);
        } else {
            let id = answer.executor_id;
            warn!("No assistant reply found for executor {id}; skipping");
        }
    }
    if messages.is_empty() {
        let text = "Aggregation failed: no assistant replies found";
        return Err(Error::new(ErrorKind::Workflow, text));
    }
    Ok(AgentResponse::new(messages))
}

impl std::fmt::Debug for ConcurrentBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConcurrentBuilder")
            .field("participants", &self.participants)
            .field("aggregator", &self.aggregator)
            .finish_non_exhaustive()
    }
}
