//! Runs an agent with test questions and scores its answers.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, AgentExt, IntoMessages, IntoTools, StopToken, Tool};

use crate::stop::ensure_running;
use crate::{
    Check, ConversationSplitter, EvalContext, EvalItem, EvalResults, Evaluator, Evaluators,
    ExpectedToolCall,
};

/// One test question, with what somebody expects.
///
/// A text is a question without expectations.
#[derive(Debug, Clone, Default)]
pub struct EvalCase {
    /// The question.
    pub query: Vec<Message>,
    /// The answer that somebody expects.
    pub expected_output: Option<Arc<str>>,
    /// The tool calls that somebody expects.
    pub expected_tool_calls: Vec<ExpectedToolCall>,
    /// An answer that exists already. With one, the agent does not run.
    pub answer: Option<AgentResponse>,
}

impl EvalCase {
    /// A question without expectations.
    pub fn new(query: impl IntoMessages) -> Self {
        Self {
            query: query.into_messages(),
            ..Self::default()
        }
    }

    /// Sets the answer that somebody expects.
    #[must_use]
    pub fn expect_output(mut self, output: impl Into<Arc<str>>) -> Self {
        self.expected_output = Some(output.into());
        self
    }

    /// Adds a tool call that somebody expects.
    #[must_use]
    pub fn expect_tool_call(mut self, call: ExpectedToolCall) -> Self {
        self.expected_tool_calls.push(call);
        self
    }

    /// Sets an answer that exists already.
    #[must_use]
    pub fn answered(mut self, answer: AgentResponse) -> Self {
        self.answer = Some(answer);
        self
    }
}

impl From<&str> for EvalCase {
    fn from(query: &str) -> Self {
        Self::new(query)
    }
}

impl From<String> for EvalCase {
    fn from(query: String) -> Self {
        Self::new(query)
    }
}

/// Runs an agent with test questions and scores its answers.
///
/// ```
/// use agent_framework_core::Agent;
/// use agent_framework_core::types::Result;
/// use agent_framework_evaluation::{AgentEvaluation, Case, EvalCase, keyword_check};
///
/// # async fn show(agent: &dyn Agent) -> Result<()> {
/// let results = AgentEvaluation::new([EvalCase::new("What is 2 + 2?").expect_output("4")])
///     .agent(agent)
///     .check(keyword_check(["4"], Case::Exact))
///     .run()
///     .await?;
/// for result in &results {
///     result.ensure_passed()?;
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use = "an evaluation does nothing before `run`"]
pub struct AgentEvaluation<'a> {
    cases: Vec<EvalCase>,
    agent: Option<&'a dyn Agent>,
    evaluators: Evaluators,
    tools: Option<Arc<[Tool]>>,
    context: Option<Arc<str>>,
    split: Option<Arc<dyn ConversationSplitter>>,
    repetitions: u32,
    name: Option<String>,
    stop: StopToken,
}

impl<'a> AgentEvaluation<'a> {
    /// An evaluation of these questions.
    pub fn new<C: Into<EvalCase>>(cases: impl IntoIterator<Item = C>) -> Self {
        Self {
            cases: cases.into_iter().map(Into::into).collect(),
            agent: None,
            evaluators: Evaluators::default(),
            tools: None,
            context: None,
            split: None,
            repetitions: 1,
            name: None,
            stop: StopToken::new(),
        }
    }

    /// Sets the agent. It is necessary when a question has no answer yet. For the other ones, it says which tools it has.
    pub fn agent(mut self, agent: &'a dyn Agent) -> Self {
        self.agent = Some(agent);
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

    /// Sets the tools of all items. Without it, each answer says which tools the model saw. The agent does not get these tools, and an
    /// empty list means that no item has tools.
    pub fn tools(mut self, tools: impl IntoTools) -> Self {
        self.tools = Some(tools.into_tools().into());
        self
    }

    /// Sets a document that all answers should follow.
    pub fn context(mut self, context: impl Into<Arc<str>>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// Sets where the answer starts in each conversation. It goes before the choice of an evaluator.
    pub fn split(mut self, split: impl ConversationSplitter + 'static) -> Self {
        self.split = Some(Arc::new(split));
        self
    }

    /// Asks each question this many times, to see whether the answers are stable. An answer that exists already counts one time.
    pub fn repetitions(mut self, count: u32) -> Self {
        self.repetitions = count;
        self
    }

    /// Sets the name of the run. Without one, it is `Eval: ` and the name of the agent.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Stops the agent and the evaluators in order when this token stops.
    pub fn stop(mut self, token: &StopToken) -> Self {
        self.stop = token.clone();
        self
    }

    /// Asks the questions one after another, each in a conversation of its own, and then runs all evaluators at the same time. There is
    /// one result for each evaluator, in their order. Checks that stand side by side give one result together.
    ///
    /// # Errors
    ///
    /// A part is missing, the agent failed, an evaluator failed, or somebody stopped the evaluation. A bad answer is no error.
    pub async fn run(self) -> Result<Vec<EvalResults>> {
        self.check_parts()?;
        let mut items = Vec::new();
        for round in 0..self.repetitions {
            for case in &self.cases {
                if round == 0 || case.answer.is_none() {
                    items.push(self.item(case).await?);
                }
            }
        }
        let name = self.name.clone().unwrap_or_else(|| self.default_name());
        let context = EvalContext::new(name).with_stop(&self.stop);
        self.evaluators.evaluate(&items, &context).await
    }

    /// Finds each mistake before the agent runs, because a run costs money.
    fn check_parts(&self) -> Result<()> {
        let is_open = self.cases.iter().any(|case| case.answer.is_none());
        let problem = if self.repetitions < 1 {
            "repetitions must be >= 1, got 0."
        } else if self.evaluators.is_empty() {
            "Add an evaluator or a check. Without one, nothing scores the answers."
        } else if is_open && self.agent.is_none() {
            "Provide an agent to run the questions, or an answer for each question."
        } else {
            return Ok(());
        };
        Err(Error::new(ErrorKind::InvalidValue, problem))
    }

    async fn item(&self, case: &EvalCase) -> Result<EvalItem> {
        let given = case.answer.as_ref();
        let fresh = match (given, self.agent) {
            (None, Some(agent)) => {
                ensure_running(&self.stop)?;
                // The run ends itself in order after the stop, so nobody drops it here.
                Some(agent.run(case.query.clone()).stop(&self.stop).await?)
            }
            _ => None,
        };
        let empty = AgentResponse::default();
        let answer = given.or(fresh.as_ref()).unwrap_or(&empty);
        let mut item = EvalItem::from_answer(case.query.clone(), answer);
        item = match &self.tools {
            Some(tools) => item.with_tools(Arc::clone(tools)),
            None => item.with_tools_of(answer, self.agent)?,
        };
        item.context.clone_from(&self.context);
        item.expected_output.clone_from(&case.expected_output);
        item.expected_tool_calls
            .clone_from(&case.expected_tool_calls);
        item.split.clone_from(&self.split);
        Ok(item)
    }

    fn default_name(&self) -> String {
        let info = self.agent.map(Agent::info);
        let name = info.and_then(|info| info.name.as_deref());
        let name = name.filter(|name| !name.is_empty());
        let name = name.or(info.map(|info| &*info.id));
        let name = name.filter(|name| !name.is_empty()).unwrap_or("agent");
        format!("Eval: {name}")
    }
}
