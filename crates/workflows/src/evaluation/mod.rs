//! Runs a workflow with test questions, and scores its agents and its output. It needs the feature `evaluation`.

mod items;

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{RecordTools, StopToken};
use agent_framework_evaluation::{
    Check, ConversationSplitter, EvalContext, EvalItem, EvalResults, Evaluator, Evaluators,
    RunStatus,
};

pub use items::{agent_items, overall_item};

use crate::{DataValue, Workflow, WorkflowData, WorkflowEvent, WorkflowResult};

/// One test question for a workflow, or a run that is over, with what somebody expects.
///
/// A text is a question without expectations.
#[derive(Clone)]
pub struct WorkflowCase {
    given: Given,
    /// The output of the workflow that somebody expects.
    pub expected_output: Option<Arc<str>>,
}

#[derive(Clone)]
enum Given {
    Input(DataValue),
    Events(Vec<WorkflowEvent>),
}

impl WorkflowCase {
    /// The workflow runs with this message.
    pub fn new(input: impl WorkflowData) -> Self {
        Self {
            given: Given::Input(DataValue::new(input)),
            expected_output: None,
        }
    }

    /// The workflow ran already, and these are its events.
    pub fn finished(events: impl Into<Vec<WorkflowEvent>>) -> Self {
        Self {
            given: Given::Events(events.into()),
            expected_output: None,
        }
    }

    /// Sets the output that somebody expects.
    #[must_use]
    pub fn expect_output(mut self, output: impl Into<Arc<str>>) -> Self {
        self.expected_output = Some(output.into());
        self
    }
}

impl From<&str> for WorkflowCase {
    fn from(question: &str) -> Self {
        Self::new(question.to_owned())
    }
}

impl From<String> for WorkflowCase {
    fn from(question: String) -> Self {
        Self::new(question)
    }
}

impl From<&WorkflowResult> for WorkflowCase {
    fn from(result: &WorkflowResult) -> Self {
        Self::finished(result.events())
    }
}

type NewWorkflow<'a> = dyn Fn() -> Result<Workflow> + Send + Sync + 'a;

/// Runs a workflow with test questions, and scores each of its agents and its output.
///
/// There is one result for each evaluator. It is about the outputs of the workflow, and its
/// [`sub_results`](EvalResults::sub_results) are about the agents.
///
/// ```
/// use agent_framework_core::types::Result;
/// use agent_framework_evaluation::{Case, keyword_check};
/// use agent_framework_workflows::Workflow;
/// use agent_framework_workflows::evaluation::{WorkflowCase, WorkflowEvaluation};
///
/// # async fn show(workflow: &Workflow) -> Result<()> {
/// let case = WorkflowCase::from("Plan a trip to Paris").expect_output("A plan for Paris");
/// let results = WorkflowEvaluation::new(workflow, [case])
///     .check(keyword_check(["Paris"], Case::Ignore))
///     .run()
///     .await?;
/// for (agent, result) in &results[0].sub_results {
///     println!("{agent}: {} of {}", result.passed(), result.total());
/// }
/// # Ok(())
/// # }
/// ```
#[must_use = "an evaluation does nothing before `run`"]
pub struct WorkflowEvaluation<'a> {
    workflow: &'a Workflow,
    new_workflow: Option<Box<NewWorkflow<'a>>>,
    cases: Vec<WorkflowCase>,
    evaluators: Evaluators,
    overall: bool,
    per_agent: bool,
    split: Option<Arc<dyn ConversationSplitter>>,
    repetitions: u32,
    name: Option<String>,
    stop: StopToken,
}

/// The items of all runs.
#[derive(Default)]
struct Items {
    agents: BTreeMap<String, Vec<EvalItem>>,
    overall: Vec<EvalItem>,
    /// How many runs had no output.
    silent: usize,
}

impl<'a> WorkflowEvaluation<'a> {
    /// An evaluation of this workflow with these questions or finished runs.
    pub fn new<C: Into<WorkflowCase>>(
        workflow: &'a Workflow,
        cases: impl IntoIterator<Item = C>,
    ) -> Self {
        Self {
            workflow,
            new_workflow: None,
            cases: cases.into_iter().map(Into::into).collect(),
            evaluators: Evaluators::default(),
            overall: true,
            per_agent: true,
            split: None,
            repetitions: 1,
            name: None,
            stop: StopToken::new(),
        }
    }

    /// Makes a new workflow for each run. A workflow keeps the conversations of its agents and its state, so without this a question
    /// can see the ones before it.
    pub fn new_for_each_run(
        mut self,
        make: impl Fn() -> Result<Workflow> + Send + Sync + 'a,
    ) -> Self {
        self.new_workflow = Some(Box::new(make));
        self
    }

    /// Adds an evaluator. At least one evaluator or one check is necessary.
    pub fn evaluator(mut self, evaluator: impl Evaluator + 'static) -> Self {
        self.evaluators = self.evaluators.evaluator(evaluator);
        self
    }

    /// Adds a check.
    pub fn check(mut self, check: Check) -> Self {
        self.evaluators = self.evaluators.check(check);
        self
    }

    /// Scores only the agents, and not the output of the workflow. The results have no counts of their own then.
    pub fn only_agents(mut self) -> Self {
        (self.overall, self.per_agent) = (false, true);
        self
    }

    /// Scores only the output of the workflow, and not each agent.
    pub fn only_overall(mut self) -> Self {
        (self.overall, self.per_agent) = (true, false);
        self
    }

    /// Sets where the answer starts in each conversation. It goes before the choice of an evaluator.
    pub fn split(mut self, split: impl ConversationSplitter + 'static) -> Self {
        self.split = Some(Arc::new(split));
        self
    }

    /// Asks each question this many times, to see whether the answers are stable. A finished run counts one time.
    pub fn repetitions(mut self, count: u32) -> Self {
        self.repetitions = count;
        self
    }

    /// Sets the name of the run. Without one, it is `Workflow Eval: ` and the name of the workflow.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Stops the workflow and the evaluators in order when this token stops.
    pub fn stop(mut self, token: &StopToken) -> Self {
        self.stop = token.clone();
        self
    }

    /// Asks the questions one after another. Then the evaluators score one agent after another, and the outputs at the end. There is one
    /// result for each evaluator, in their order.
    ///
    /// When some runs have an output and others have none, for example because they wait for an answer, the results are `partial`.
    ///
    /// # Errors
    ///
    /// A part is missing, the workflow or an evaluator failed, there is nothing to score, or somebody stopped the evaluation. A bad
    /// answer is no error.
    pub async fn run(self) -> Result<Vec<EvalResults>> {
        self.check_parts()?;
        let items = self.items().await?;
        let default = || format!("Workflow Eval: {}", self.workflow.name());
        let name = self.name.clone().unwrap_or_else(default);
        let mut agents: Vec<BTreeMap<String, EvalResults>> = Vec::new();
        for (id, items) in &items.agents {
            let results = self.score(items, format!("{name} — {id}")).await?;
            agents.resize_with(results.len(), BTreeMap::new);
            for (of_evaluator, result) in agents.iter_mut().zip(results) {
                of_evaluator.insert(id.clone(), result);
            }
        }
        if items.overall.is_empty() {
            return Ok(agents.into_iter().map(only_sub_results).collect());
        }
        let mut results = self
            .score(&items.overall, format!("{name} — overall"))
            .await?;
        let mut agents = agents.into_iter();
        for result in &mut results {
            result.sub_results = agents.next().unwrap_or_default();
            if items.silent > 0 && result.status == RunStatus::COMPLETED {
                let all = items.silent + items.overall.len();
                let text = format!("{} of {all} runs had no output to score.", items.silent);
                result.status = RunStatus::PARTIAL;
                result.error = Some(text);
            }
        }
        Ok(results)
    }

    async fn score(&self, items: &[EvalItem], name: String) -> Result<Vec<EvalResults>> {
        let context = EvalContext::new(name).with_stop(&self.stop);
        self.evaluators.evaluate(items, &context).await
    }

    /// Finds each mistake before the workflow runs, because a run costs money.
    fn check_parts(&self) -> Result<()> {
        let problem = if self.repetitions < 1 {
            "repetitions must be >= 1, got 0."
        } else if self.cases.is_empty() {
            "Provide either a question or a finished run."
        } else {
            return self.evaluators.ensure_some();
        };
        Err(Error::new(ErrorKind::InvalidValue, problem))
    }

    async fn items(&self) -> Result<Items> {
        let mut items = Items::default();
        for round in 0..self.repetitions {
            for case in &self.cases {
                match &case.given {
                    Given::Input(input) => {
                        let result = self.ask(input).await?;
                        let events = result.events();
                        let item = items::overall(items::question(input), events)?;
                        self.add(&mut items, case, events, item)?;
                    }
                    Given::Events(events) if round == 0 => {
                        self.add(&mut items, case, events, overall_item(events)?)?;
                    }
                    Given::Events(_) => {}
                }
            }
        }
        if items.agents.is_empty() && items.overall.is_empty() {
            let text = "Nothing to score: no agent gave an answer, and the workflow has no output. Use agents as executors, and check \
                        which executors give the output of the workflow.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(items)
    }

    /// After the stop, nobody makes one more workflow.
    fn ensure_running(&self) -> Result<()> {
        let Some(reason) = self.stop.reason() else {
            return Ok(());
        };
        let text = format!("The evaluation was stopped: {}.", reason.as_str());
        Err(Error::new(ErrorKind::Cancelled, text).with_detail(reason))
    }

    async fn ask(&self, input: &DataValue) -> Result<WorkflowResult> {
        self.ensure_running()?;
        let fresh = self.new_workflow.as_ref().map(|make| make()).transpose()?;
        let workflow = fresh.as_ref().unwrap_or(self.workflow);
        // The run ends itself in order after the stop, so nobody drops it here.
        let run = workflow.run(input.clone()).value(RecordTools);
        run.stop(&self.stop).await
    }

    fn add(
        &self,
        items: &mut Items,
        case: &WorkflowCase,
        events: &[WorkflowEvent],
        overall: Option<EvalItem>,
    ) -> Result<()> {
        if self.per_agent {
            for (id, mut new) in agent_items(events, Some(self.workflow))? {
                for item in &mut new {
                    item.split.clone_from(&self.split);
                }
                items.agents.entry(id).or_default().append(&mut new);
            }
        }
        if !self.overall {
            return Ok(());
        }
        let Some(mut item) = overall else {
            items.silent += 1;
            return Ok(());
        };
        item.expected_output.clone_from(&case.expected_output);
        item.split.clone_from(&self.split);
        items.overall.push(item);
        Ok(())
    }
}

/// The result of an evaluator that scored only the agents. It has no counts, because nobody scored the workflow itself.
fn only_sub_results(agents: BTreeMap<String, EvalResults>) -> EvalResults {
    let provider = agents.values().next().map(|one| one.provider.clone());
    let mut results = EvalResults::new(provider.unwrap_or_default());
    "aggregate".clone_into(&mut results.eval_id);
    "aggregate".clone_into(&mut results.run_id);
    if agents
        .values()
        .any(|one| one.status != RunStatus::COMPLETED)
    {
        results.status = RunStatus::PARTIAL;
    }
    results.sub_results = agents;
    results
}
