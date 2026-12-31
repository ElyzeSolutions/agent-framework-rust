//! One node of the graph: it reads the state, runs its action and writes the state.

use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Agent, StateId};
use agent_framework_workflows::{Context, Executor, ExecutorBuilder, HandlerResult, WorkflowData};

use super::step::Step;
use crate::definition::AllowedValues;
use crate::formula::{FormulaClock, FormulaRandom};
use crate::state::{StateLimits, WorkflowState};
use crate::value::Record;

/// Where the state of a workflow is in the shared state of the run. It is the name in the other frameworks.
pub(super) const STATE: &str = "_declarative_workflow_state";

/// What a node can send and yield.
pub(crate) type Place = Context<Step, String>;

/// What all nodes of a workflow share.
#[derive(Clone, Debug)]
pub(crate) struct Shared {
    pub(crate) limits: StateLimits,
    pub(crate) values: AllowedValues,
    pub(crate) clock: FormulaClock,
    /// Where each run starts. None: each run has its own place.
    pub(crate) random: Option<FormulaRandom>,
}

impl Shared {
    /// The state of a new run.
    pub(super) fn new_state(&self, inputs: Record) -> Result<WorkflowState> {
        let state = WorkflowState::with_limits(inputs, self.limits)?;
        let random = self.random.clone().unwrap_or_default();
        Ok(self.around(state.formula_random(random)))
    }

    /// Gives a state what it needs for its formulas and does not save.
    fn around(&self, state: WorkflowState) -> WorkflowState {
        state
            .allowed_values(self.values.clone())
            .formula_clock(self.clock.clone())
    }
}

/// One run of an action.
pub(crate) struct Call {
    pub(crate) state: WorkflowState,
    pub(crate) ctx: Place,
    /// The message that started the action.
    pub(crate) step: Step,
}

impl Call {
    pub(super) fn open(shared: &Shared, ctx: Place, step: Step) -> Result<Self> {
        let state = match ctx.get_state::<JsonMap>(STATE)? {
            Some(saved) => shared.around(WorkflowState::from_json(&saved, shared.limits)?),
            None => shared.new_state(Record::new())?,
        };
        Ok(Self { state, ctx, step })
    }

    /// Writes the state and tells the next node. Nothing to tell: the workflow ends here, or it waits for an answer.
    pub(super) fn close(self, step: Option<Step>) -> Result<()> {
        self.ctx.set_state(STATE, self.state.to_json())?;
        if let Some(step) = step {
            self.ctx.send(step);
        }
        Ok(())
    }
}

/// What an action does. It has read its fields before, so a mistake in them shows when the workflow is built.
pub(crate) trait Action: Send + Sync + 'static {
    /// Runs the action. `None` ends this way through the graph, for example until an answer comes.
    fn run(&self, call: &mut Call) -> impl Future<Output = Result<Option<Step>>> + Send;

    /// The agents that it can start.
    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        Vec::new()
    }

    /// The memories of the tools that it can call.
    fn tool_state(&self) -> Vec<StateId> {
        Vec::new()
    }
}

/// An action that asks the outside: it asks `Q` and needs `A`.
pub(crate) trait Asking<Q, A>: Action {
    /// Goes on with an answer.
    fn resume(
        &self,
        call: &mut Call,
        question: Q,
        answer: A,
    ) -> impl Future<Output = Result<Option<Step>>> + Send;
}

/// An action that waits for nothing.
pub(crate) struct Quick<F>(pub(crate) F);

impl<F> Action for Quick<F>
where
    F: Fn(&mut Call) -> Result<Option<Step>> + Send + Sync + 'static,
{
    fn run(&self, call: &mut Call) -> impl Future<Output = Result<Option<Step>>> + Send {
        std::future::ready((self.0)(call))
    }
}

/// The names of a node.
#[derive(Clone, Copy)]
pub(crate) struct Names<'n> {
    pub(crate) id: &'n str,
    pub(crate) kind: &'n str,
}

fn start(names: Names<'_>, shared: &Shared, action: &Arc<impl Action>) -> ExecutorBuilder {
    let (agents, memories) = (action.agents(), action.tool_state());
    let (action, shared) = (Arc::clone(action), shared.clone());
    let run = move |step: Step, ctx: Place| {
        let (action, shared) = (Arc::clone(&action), shared.clone());
        async move {
            let mut call = Call::open(&shared, ctx, step)?;
            let next = action.run(&mut call).await?;
            HandlerResult::Ok(call.close(next)?)
        }
    };
    let builder = Executor::builder(names.id).kind(names.kind).on(run);
    builder.holds_agents(agents).holds_state(memories)
}

/// Makes a node of an action.
///
/// # Errors
///
/// The id is empty.
pub(crate) fn node(names: Names<'_>, shared: &Shared, action: impl Action) -> Result<Executor> {
    start(names, shared, &Arc::new(action)).build()
}

/// Adds the way back with an answer.
fn answers<Q: WorkflowData, A: WorkflowData>(
    builder: ExecutorBuilder,
    shared: &Shared,
    action: &Arc<impl Asking<Q, A>>,
) -> ExecutorBuilder {
    let (action, shared) = (Arc::clone(action), shared.clone());
    let resume = move |question: Q, answer: A, ctx: Place| {
        let (action, shared) = (Arc::clone(&action), shared.clone());
        async move {
            let mut call = Call::open(&shared, ctx, Step::Done)?;
            let next = action.resume(&mut call, question, answer).await?;
            HandlerResult::Ok(call.close(next)?)
        }
    };
    builder.on_answer(resume)
}

/// Makes a node of an action that asks.
///
/// # Errors
///
/// The id is empty.
pub(crate) fn asking<Q: WorkflowData, A: WorkflowData>(
    names: Names<'_>,
    shared: &Shared,
    action: impl Asking<Q, A>,
) -> Result<Executor> {
    let action = Arc::new(action);
    answers(start(names, shared, &action), shared, &action).build()
}

/// Makes a node of a tool that can ask whether it can run, and then for the result.
///
/// # Errors
///
/// The id is empty.
pub(crate) fn asking_twice<Q, A, R, B, T>(
    names: Names<'_>,
    shared: &Shared,
    action: T,
) -> Result<Executor>
where
    Q: WorkflowData,
    A: WorkflowData,
    R: WorkflowData,
    B: WorkflowData,
    T: Asking<Q, A> + Asking<R, B>,
{
    let action = Arc::new(action);
    let builder = start(names, shared, &action);
    let builder = answers::<Q, A>(builder, shared, &action);
    answers::<R, B>(builder, shared, &action).build()
}
