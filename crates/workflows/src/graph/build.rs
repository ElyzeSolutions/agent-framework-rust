//! Puts a workflow together, edge by edge.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use agent_framework_core::telemetry::{Telemetry, features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};

use super::designation::Choice;
use super::{
    Condition, Designation, EdgeGroup, EdgeGroupKind, GraphProblem, Node, Selection, SwitchCase,
    WorkflowGraph, list,
};
use crate::spans::{Hidden, Spans, Work};
use crate::{CheckpointStorage, Executor, Workflow, WorkflowSpan};

/// The branches of a switch, see [`WorkflowBuilder::switch`].
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Switch(Vec<(Option<Condition>, Node)>);

impl Switch {
    /// A switch without branches.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a branch. The branches are asked in this order.
    pub fn case(mut self, condition: Condition, target: impl Into<Node>) -> Self {
        self.0.push((Some(condition), target.into()));
        self
    }

    /// The branch for all other messages. Each switch needs one.
    pub fn otherwise(mut self, target: impl Into<Node>) -> Self {
        self.0.push((None, target.into()));
        self
    }
}

/// Puts a workflow together. The first mistake comes out of [`WorkflowBuilder::build`].
///
/// ```
/// use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let upper = Executor::function("upper", |text: String, ctx: Context<String>| async move {
///     ctx.send(text.to_uppercase());
///     Ok(())
/// })?;
/// let exclaim = Executor::function("exclaim", |text: String, ctx: Context<(), String>| async move {
///     ctx.output(format!("{text}!"));
///     Ok(())
/// })?;
/// let workflow = WorkflowBuilder::new(&upper).edge(&upper, &exclaim).build()?;
/// assert_eq!(workflow.start_id(), "upper");
/// # Ok(())
/// # }
/// ```
#[must_use]
pub struct WorkflowBuilder {
    start: Node,
    executors: Vec<Executor>,
    groups: Vec<EdgeGroup>,
    outputs: Choice,
    intermediates: Choice,
    settings: Settings,
    error: Option<Error>,
}

/// Who remembers the conversation when a workflow is an agent and a session has a history, see [`WorkflowBuilder::conversation`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HistoryKeeper {
    /// Each run gets the whole history before its new messages. The agents of the workflow also remember the runs before, so they can
    /// see a message again. Python does the same.
    #[default]
    EachRun,
    /// Each run gets the whole history, and the agents of the workflow forget the runs before it. An agent executor with a session of
    /// the program does not forget.
    Anew,
    /// The workflow keeps the whole conversation itself, with its own answers. A run gets only the messages that the workflow does not
    /// have. That is the whole history for a new workflow, for example after a restart, and nothing when its state is there. A
    /// checkpoint knows how far its state goes. For another session, the shared state is empty again and all executors forget the
    /// conversation, see [`ExecutorBuilder::on_forget`](crate::ExecutorBuilder::on_forget).
    Kept,
}

/// Everything about a workflow that is not in its graph.
#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) max_iterations: usize,
    pub(crate) sensitive: Option<bool>,
    pub(crate) storage: Option<Arc<dyn CheckpointStorage>>,
    /// The switches for the build, and for each run without its own.
    pub(crate) telemetry: Option<Telemetry>,
    pub(crate) hidden: Hidden,
    pub(crate) conversation: HistoryKeeper,
    feature: u8,
}

impl WorkflowBuilder {
    /// Starts with the executor that gets the input.
    pub fn new(start: impl Into<Node>) -> Self {
        let start = start.into();
        let mut builder = Self {
            start: start.clone(),
            executors: Vec::new(),
            groups: Vec::new(),
            outputs: Choice::None,
            intermediates: Choice::None,
            settings: Settings {
                name: None,
                description: None,
                max_iterations: 100,
                sensitive: None,
                storage: None,
                telemetry: None,
                hidden: Hidden::default(),
                conversation: HistoryKeeper::EachRun,
                feature: features::WORKFLOW,
            },
            error: None,
        };
        builder.add(start);
        builder
    }

    fn fail(&mut self, error: Error) {
        self.error.get_or_insert(error);
    }

    /// Adds an executor once and gives its id.
    fn add(&mut self, node: Node) -> String {
        let executor = match node.executor(&self.executors) {
            Ok(executor) => executor,
            Err(error) => {
                self.fail(error);
                return String::new();
            }
        };
        let id = executor.id().to_owned();
        match self.executors.iter().find(|known| known.id() == id) {
            Some(known) if known.is_same(&executor) => {}
            Some(_) => {
                let executor_id = id.clone();
                self.fail(GraphProblem::ExecutorDuplication { executor_id }.into_error());
            }
            None => {
                self.executors.push(executor);
                self.add_group(EdgeGroup::internal(&id));
            }
        }
        id
    }

    fn add_all<N: Into<Node>>(&mut self, nodes: impl IntoIterator<Item = N>) -> Vec<String> {
        let nodes = nodes.into_iter();
        nodes.map(|node| self.add(node.into())).collect()
    }

    fn add_group(&mut self, group: Result<EdgeGroup>) {
        match group {
            Ok(group) => self.groups.push(group),
            Err(error) => self.fail(error),
        }
    }

    /// The name of the workflow. A checkpoint belongs to a name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.settings.name = Some(name.into());
        self
    }

    /// What the workflow is for.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.settings.description = Some(description.into());
        self
    }

    /// The most rounds of one run. The default is 100. It stops a loop that has no end.
    pub fn max_iterations(mut self, rounds: usize) -> Self {
        self.settings.max_iterations = rounds;
        self
    }

    /// Puts the texts of errors into the events of failures, or keeps them out: a text can hold data of a person, and without it the
    /// event names only the kind of error. Without this call the switch for private data of the [`Telemetry`] decides. The error of
    /// the run always has its text.
    pub fn sensitive_data(mut self, allowed: bool) -> Self {
        self.settings.sensitive = Some(allowed);
        self
    }

    /// Uses these switches for the spans of the build and of each run, and for the agents inside. A run can have its own ones as a
    /// [value](crate::WorkflowRun::value). Without both, the switches of the process count.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.settings.telemetry = Some(telemetry);
        self
    }

    /// Leaves out one kind of spans, for example the one of the edges in a graph with very many messages.
    pub fn hide_span(mut self, kind: WorkflowSpan) -> Self {
        self.settings.hidden = self.settings.hidden.with(kind);
        self
    }

    /// Says who remembers the conversation when the workflow is an agent. Without it, each run gets the whole history.
    pub const fn conversation(mut self, conversation: HistoryKeeper) -> Self {
        self.settings.conversation = conversation;
        self
    }

    /// Counts the build as another [feature](agent_framework_core::telemetry::features) than a workflow of the program. A crate with
    /// ready workflows uses it.
    pub fn feature(mut self, number: u8) -> Self {
        self.settings.feature = number;
        self
    }

    /// Saves a checkpoint after each round.
    pub fn checkpoints(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.settings.storage = Some(storage);
        self
    }

    /// Connects two executors.
    pub fn edge(self, source: impl Into<Node>, target: impl Into<Node>) -> Self {
        self.single(source.into(), target.into(), None)
    }

    /// Connects two executors for the messages that fit a condition.
    pub fn edge_when(
        self,
        source: impl Into<Node>,
        target: impl Into<Node>,
        condition: Condition,
    ) -> Self {
        self.single(source.into(), target.into(), Some(condition))
    }

    fn single(mut self, source: Node, target: Node, condition: Option<Condition>) -> Self {
        let (source, target) = (self.add(source), self.add(target));
        self.add_group(EdgeGroup::single(source, target, condition));
        self
    }

    /// Connects executors one after the other.
    pub fn chain<N: Into<Node>>(mut self, executors: impl IntoIterator<Item = N>) -> Self {
        let ids = self.add_all(executors);
        if ids.len() < 2 {
            self.fail(Error::new(
                ErrorKind::InvalidValue,
                "At least two executors are required to form a chain.",
            ));
        }
        for (source, target) in ids.iter().zip(ids.iter().skip(1)) {
            self.add_group(EdgeGroup::single(source, target, None));
        }
        self
    }

    /// Writes a text at the edges that the last call added, in a drawing of the workflow. After a [`chain`](Self::chain), it is only at
    /// the last edge.
    pub fn label(mut self, text: impl Into<String>) -> Self {
        let mut groups = self.groups.iter_mut().rev();
        let last = groups.find(|group| !matches!(group.kind(), EdgeGroupKind::Internal));
        if let Some(group) = last {
            group.set_label(text.into());
        } else {
            let text = "A label needs an edge. Add the edge first.";
            self.fail(Error::new(ErrorKind::InvalidValue, text));
        }
        self
    }

    /// Sends each message of the source to all targets at the same time.
    pub fn fan_out<N: Into<Node>>(
        self,
        source: impl Into<Node>,
        targets: impl IntoIterator<Item = N>,
    ) -> Self {
        self.spread(source.into(), targets, None)
    }

    /// Sends each message of the source to the targets that the selection chooses.
    pub fn fan_out_select<N: Into<Node>>(
        self,
        source: impl Into<Node>,
        targets: impl IntoIterator<Item = N>,
        selection: Selection,
    ) -> Self {
        self.spread(source.into(), targets, Some(selection))
    }

    fn spread<N: Into<Node>>(
        mut self,
        source: Node,
        targets: impl IntoIterator<Item = N>,
        selection: Option<Selection>,
    ) -> Self {
        let source = self.add(source);
        let targets = self.add_all(targets);
        self.add_group(EdgeGroup::fan_out(&source, targets, selection));
        self
    }

    /// Sends one list to the target when each source has sent something. The handler of the target takes a `Vec`.
    pub fn fan_in<N: Into<Node>>(
        mut self,
        sources: impl IntoIterator<Item = N>,
        target: impl Into<Node>,
    ) -> Self {
        let sources = self.add_all(sources);
        let target = self.add(target.into());
        self.add_group(EdgeGroup::fan_in(sources, &target));
        self
    }

    /// Sends each message of the source to the first branch that fits.
    pub fn switch(mut self, source: impl Into<Node>, switch: Switch) -> Self {
        let source = self.add(source.into());
        let mut cases = Vec::with_capacity(switch.0.len());
        for (condition, target) in switch.0 {
            let target_id = self.add(target);
            cases.push(match condition {
                Some(condition) => SwitchCase::Case {
                    condition,
                    target_id,
                },
                None => SwitchCase::Default { target_id },
            });
        }
        self.add_group(EdgeGroup::switch(&source, cases));
        self
    }

    /// Only the outputs of these executors are outputs of the workflow. Without any choice, all outputs are.
    pub fn output_from<N: Into<Node>>(mut self, executors: impl IntoIterator<Item = N>) -> Self {
        self.outputs = Choice::List(executors.into_iter().map(Into::into).collect());
        self
    }

    /// The outputs of all executors are outputs of the workflow.
    pub fn output_from_all(mut self) -> Self {
        self.outputs = Choice::All;
        self
    }

    /// The outputs of these executors are progress, not outputs of the workflow.
    pub fn intermediate_from<N: Into<Node>>(
        mut self,
        executors: impl IntoIterator<Item = N>,
    ) -> Self {
        self.intermediates = Choice::List(executors.into_iter().map(Into::into).collect());
        self
    }

    /// The outputs of all executors are progress.
    pub fn intermediate_from_all(mut self) -> Self {
        self.intermediates = Choice::All;
        self
    }

    /// The outputs of all executors that [`WorkflowBuilder::output_from`] does not name are progress.
    pub fn intermediate_from_others(mut self) -> Self {
        self.intermediates = Choice::Others;
        self
    }

    fn designation(&self) -> Result<Designation> {
        let all = || {
            let executors = self.executors.iter();
            executors
                .filter(|one| !one.workflow_output_types().is_empty())
                .map(|one| one.id().to_owned())
                .collect::<Vec<_>>()
        };
        let ids = |nodes: &[Node]| nodes.iter().map(|node| node.id(&self.executors)).collect();
        let outputs = match &self.outputs {
            Choice::None | Choice::Others => None,
            Choice::List(nodes) => Some(ids(nodes)),
            Choice::All => Some(all()),
        };
        let intermediates = match &self.intermediates {
            Choice::None => None,
            Choice::List(nodes) => Some(ids(nodes)),
            Choice::All => Some(all()),
            Choice::Others => {
                let taken = outputs.as_deref().unwrap_or_default();
                let mut others = all();
                others.retain(|id| !taken.contains(id));
                Some(others)
            }
        };
        if outputs.is_none() && intermediates.is_none() {
            return Ok(Designation::default());
        }
        let outputs = outputs.unwrap_or_default();
        let intermediates = intermediates.unwrap_or_default();
        if outputs.is_empty() && intermediates.is_empty() {
            let text = "Explicit workflow output designation must include at least one output or intermediate executor.";
            return Err(GraphProblem::Outputs(text.to_owned()).into_error());
        }
        for (kind, ids) in [("output", &outputs), ("intermediate", &intermediates)] {
            let mut seen = HashSet::new();
            let double: BTreeSet<&String> = ids.iter().filter(|id| !seen.insert(*id)).collect();
            if !double.is_empty() {
                let text = format!("Duplicate {kind} executor designation(s): {}", list(double));
                return Err(GraphProblem::Outputs(text).into_error());
            }
        }
        Ok(Designation {
            outputs: Some(outputs.into_iter().collect()),
            intermediates: intermediates.into_iter().collect(),
        })
    }

    /// Checks the graph and makes the workflow.
    ///
    /// # Errors
    ///
    /// The first mistake. A mistake in the graph has a [`GraphProblem`] in its details.
    pub fn build(self) -> Result<Workflow> {
        let Settings {
            telemetry, hidden, ..
        } = &self.settings;
        let telemetry = telemetry.clone();
        let spans = Spans::new(
            telemetry.as_ref().unwrap_or_else(|| Telemetry::process()),
            *hidden,
        );
        let (work, feature) = (spans.build(), self.settings.feature);
        let result = work.span().in_scope(|| self.check(&work));
        work.built(&result);
        if result.is_ok() {
            mark_feature_used(feature);
        }
        result
    }

    fn check(mut self, work: &Work) -> Result<Workflow> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        let designation = self.designation()?;
        let start = self.start.id(&self.executors);
        let graph = WorkflowGraph::new(start, self.executors, self.groups)?;
        graph.validate(&designation)?;
        work.event("build.validation_completed");
        Workflow::new(graph, designation, self.settings)
    }
}

impl std::fmt::Debug for WorkflowBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowBuilder")
            .field("start", &self.start)
            .field("executors", &self.executors)
            .finish_non_exhaustive()
    }
}
